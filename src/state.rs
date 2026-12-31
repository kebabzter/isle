//! Everything the island knows (`Model`) and what it is showing (`Ui`).
//! Neither touches Wayland or the clock directly, so both can be tested.

use std::time::{Duration, Instant};

use jiff::civil::DateTime;

use crate::launch::{Entry, Launcher, Mode};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Workspace(i64),
    TogglePanel,
    Volume(f32),
    VolumeStep(f32),
    ToggleMute,
    CycleSink(i32),
    ToggleMic,
    ToggleDnd,
    CycleLayout,
    PlayPause,
    Next,
    Previous,
    StartPlayer,
    Pick(usize),
    SwitchMode(Mode),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub monitor: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub focused: bool,
    pub workspace: i64,
    pub fullscreen: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hypr {
    pub workspaces: Vec<Workspace>,
    pub monitors: Vec<Monitor>,
    /// Short layout names, such as `us` and `bg`.
    pub layouts: Vec<String>,
    pub layout: usize,
}

impl Hypr {
    pub fn focused(&self) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.focused)
    }

    pub fn fullscreen_on(&self, monitor: &str) -> bool {
        self.monitors.iter().any(|m| m.name == monitor && m.fullscreen)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sink {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Audio {
    pub volume: f32,
    pub muted: bool,
    pub sink: String,
    pub sinks: Vec<Sink>,
    /// `None` when there is no input device.
    pub mic_muted: Option<bool>,
}

impl Audio {
    pub fn percent(&self) -> i32 {
        (self.volume * 100.0).round() as i32
    }

    pub fn sink_label(&self) -> &str {
        self.sinks.iter().find(|s| s.name == self.sink).map_or(&self.sink, |s| &s.label)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
    /// Minutes until empty or full, when the kernel reports a rate.
    pub minutes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Net {
    Offline,
    Wired,
    Wifi { ssid: String, strength: u8 },
    /// Connected through something else, such as a phone or a VPN.
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Timer {
    /// Ends at this Unix time.
    Running(i64),
    /// Seconds left.
    Paused(i64),
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub length: Duration,
    /// Position at `since`; it advances by itself while playing.
    pub position: Duration,
    pub since: Instant,
}

impl Player {
    pub fn position_at(&self, now: Instant) -> Duration {
        let ran = if self.playing { now.saturating_duration_since(self.since) } else { Duration::ZERO };
        let at = self.position + ran;
        if self.length.is_zero() { at } else { at.min(self.length) }
    }

    fn same_track(&self, o: &Player) -> bool {
        self.title == o.title && self.artist == o.artist
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Flash {
    Volume,
    Mic(bool),
    Brightness(f32),
    Layout,
    Dnd(bool),
    Power { plugged: bool, percent: u8 },
    BatteryLow(u8),
    Net,
    Track,
    TimerDone,
    /// Something could not be started.
    Failed(String),
}

impl Flash {
    pub fn lasts(&self) -> Duration {
        Duration::from_millis(match self {
            Flash::Volume | Flash::Brightness(_) | Flash::Mic(_) | Flash::Layout => 1300,
            Flash::Dnd(_) | Flash::Power { .. } | Flash::Net => 1800,
            Flash::Track => 2800,
            Flash::BatteryLow(_) | Flash::TimerDone | Flash::Failed(_) => 6000,
        })
    }

    /// Only direct feedback to a key press may cover a fullscreen window.
    fn over_fullscreen(&self) -> bool {
        matches!(self, Flash::Volume | Flash::Brightness(_))
    }
}

/// News from a source thread. `None` means the source has nothing to offer.
#[derive(Clone, Debug)]
pub enum Event {
    Hypr(Hypr),
    Audio(Option<Audio>),
    Battery(Option<Battery>),
    Brightness(f32),
    Net(Option<Net>),
    Dnd(Option<bool>),
    Timer(Option<Timer>),
    Player(Option<Player>),
    Entries(Mode, Vec<Entry>),
    Command(Command),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Launch(Mode),
    Panel,
    Peek,
    Quit,
}

#[derive(Debug)]
pub struct Model {
    pub now: DateTime,
    pub unix: i64,
    pub instant: Instant,
    pub hypr: Hypr,
    pub audio: Option<Audio>,
    pub battery: Option<Battery>,
    pub brightness: Option<f32>,
    pub net: Option<Net>,
    pub dnd: Option<bool>,
    pub timer: Option<Timer>,
    pub player: Option<Player>,
    /// Drives the equaliser bars.
    pub beat: u32,
    warned: u8,
}

const LOW: [u8; 3] = [15, 10, 5];

impl Model {
    pub fn new(now: DateTime, unix: i64) -> Self {
        Model {
            now,
            unix,
            instant: Instant::now(),
            hypr: Hypr::default(),
            audio: None,
            battery: None,
            brightness: None,
            net: None,
            dnd: None,
            timer: None,
            player: None,
            beat: 0,
            warned: 100,
        }
    }

    pub fn timer_left(&self) -> Option<i64> {
        match self.timer {
            Some(Timer::Running(end)) => Some((end - self.unix).max(0)),
            Some(Timer::Paused(left)) => Some(left),
            _ => None,
        }
    }

    /// Store news and say whether it deserves a flash. The first value from a
    /// source never does: that is just startup.
    pub fn apply(&mut self, event: Event) -> Option<Flash> {
        match event {
            Event::Hypr(new) => {
                let changed = !self.hypr.layouts.is_empty()
                    && self.hypr.layouts == new.layouts
                    && self.hypr.layout != new.layout;
                self.hypr = new;
                changed.then_some(Flash::Layout)
            }
            Event::Audio(new) => {
                let old = std::mem::replace(&mut self.audio, new);
                let (old, new) = (old?, self.audio.as_ref()?);
                if old.sink == new.sink
                    && (old.percent() != new.percent() || old.muted != new.muted)
                {
                    return Some(Flash::Volume);
                }
                match (old.mic_muted, new.mic_muted) {
                    (Some(a), Some(b)) if a != b => Some(Flash::Mic(b)),
                    _ => None,
                }
            }
            Event::Battery(new) => {
                let old = std::mem::replace(&mut self.battery, new);
                let new = self.battery.as_ref()?;
                if new.plugged {
                    self.warned = 100;
                }
                let old = old?;
                if old.plugged != new.plugged {
                    return Some(Flash::Power { plugged: new.plugged, percent: new.percent });
                }
                // Warn once at each threshold on the way down.
                let step = LOW.into_iter().filter(|&l| new.percent <= l).min()?;
                if !new.plugged && step < self.warned {
                    self.warned = step;
                    return Some(Flash::BatteryLow(new.percent));
                }
                None
            }
            Event::Brightness(new) => {
                let old = self.brightness.replace(new)?;
                ((old - new).abs() > 0.001).then_some(Flash::Brightness(new))
            }
            Event::Net(new) => {
                let old = std::mem::replace(&mut self.net, new);
                let (old, new) = (old?, self.net.as_ref()?);
                let same = match (&old, new) {
                    // Signal strength changes all the time.
                    (Net::Wifi { ssid: a, .. }, Net::Wifi { ssid: b, .. }) => a == b,
                    (a, b) => a == b,
                };
                (!same).then_some(Flash::Net)
            }
            Event::Dnd(new) => {
                let old = std::mem::replace(&mut self.dnd, new);
                let (old, new) = (old?, new?);
                (old != new).then_some(Flash::Dnd(new))
            }
            Event::Timer(new) => {
                let old = std::mem::replace(&mut self.timer, new);
                (self.timer == Some(Timer::Done) && matches!(old, Some(Timer::Running(_))))
                    .then_some(Flash::TimerDone)
            }
            Event::Player(new) => {
                let old = std::mem::replace(&mut self.player, new);
                let new = self.player.as_ref()?;
                let news = match &old {
                    Some(old) => !old.same_track(new) || (!old.playing && new.playing),
                    None => false,
                };
                (news && new.playing && !new.title.is_empty()).then_some(Flash::Track)
            }
            Event::Entries(..) | Event::Command(_) => None,
        }
    }
}

/// Rows of the panel that react to the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelRow {
    Player,
    Volume,
    Output,
    Mic,
    Layout,
    Dnd,
}

impl PanelRow {
    pub const ALL: [PanelRow; 6] = [
        PanelRow::Player,
        PanelRow::Volume,
        PanelRow::Output,
        PanelRow::Mic,
        PanelRow::Layout,
        PanelRow::Dnd,
    ];

    pub fn offset(self, by: i32) -> PanelRow {
        let at = Self::ALL.iter().position(|r| *r == self).unwrap_or(0) as i32;
        Self::ALL[(at + by).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

/// What is on screen right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Hidden,
    Bar,
    Flash,
    Panel,
    Launcher,
}

const DWELL: Duration = Duration::from_millis(120);
const GRACE: Duration = Duration::from_millis(350);
const PEEK: Duration = Duration::from_millis(3000);

#[derive(Debug)]
pub struct Ui {
    /// Name of the monitor the island is on.
    pub monitor: String,
    pub launcher: Launcher,
    pub row: PanelRow,
    page: View,
    flash: Option<(Flash, Instant)>,
    /// The pointer rests on the screen edge since then.
    edge: Option<(String, Instant)>,
    /// Hide the bar at this time, unless the pointer returns.
    hide_at: Option<Instant>,
}

impl Ui {
    pub fn new(launcher: Launcher) -> Self {
        Ui {
            monitor: String::new(),
            launcher,
            row: PanelRow::Volume,
            page: View::Hidden,
            flash: None,
            edge: None,
            hide_at: None,
        }
    }

    pub fn view(&self) -> View {
        match (self.page, &self.flash) {
            (View::Panel | View::Launcher, _) => self.page,
            (_, Some(_)) => View::Flash,
            (page, None) => page,
        }
    }

    pub fn flash(&self) -> Option<&Flash> {
        self.flash.as_ref().map(|(f, _)| f)
    }

    /// Whether the island should own the keyboard and see outside clicks.
    pub fn is_modal(&self) -> bool {
        matches!(self.page, View::Panel | View::Launcher)
    }

    pub fn edge_enter(&mut self, monitor: &str, now: Instant) {
        self.edge = Some((monitor.to_owned(), now + DWELL));
    }

    pub fn edge_leave(&mut self) {
        self.edge = None;
    }

    pub fn island_enter(&mut self) {
        self.hide_at = None;
    }

    pub fn island_leave(&mut self, now: Instant) {
        if self.page == View::Bar {
            self.hide_at = Some(now + GRACE);
        }
    }

    pub fn show_flash(&mut self, flash: Flash, model: &Model, now: Instant) {
        if self.is_modal() {
            return;
        }
        let Some(monitor) = model.hypr.focused() else { return };
        if monitor.fullscreen && !flash.over_fullscreen() {
            return;
        }
        if self.page == View::Hidden {
            self.monitor = monitor.name.clone();
        }
        let until = now + flash.lasts();
        self.flash = Some((flash, until));
    }

    pub fn command(&mut self, command: Command, model: &Model, now: Instant) {
        let monitor = model.hypr.focused().map(|m| m.name.clone()).unwrap_or_default();
        match command {
            Command::Launch(mode) => {
                if self.page == View::Launcher && self.launcher.mode() == mode {
                    return self.close();
                }
                self.open(View::Launcher, monitor);
                self.launcher.open(mode);
            }
            Command::Panel => {
                if self.page == View::Panel {
                    return self.close();
                }
                self.open(View::Panel, monitor);
            }
            Command::Peek => {
                if self.page == View::Bar {
                    return self.close();
                }
                self.open(View::Bar, monitor);
                self.hide_at = Some(now + PEEK);
            }
            Command::Quit => {}
        }
    }

    fn open(&mut self, page: View, monitor: String) {
        // Growing out of a visible island keeps it where it is.
        if self.view() == View::Hidden || page != View::Panel {
            self.monitor = monitor;
        }
        self.page = page;
        self.flash = None;
        self.hide_at = None;
        self.edge = None;
        self.row = PanelRow::Volume;
    }

    pub fn toggle_panel(&mut self) {
        if self.page == View::Panel {
            self.close();
        } else {
            let monitor = self.monitor.clone();
            self.open(View::Panel, monitor);
        }
    }

    pub fn close(&mut self) {
        self.page = View::Hidden;
        self.flash = None;
        self.hide_at = None;
    }

    /// Let time pass. Returns whether anything visible changed.
    pub fn tick(&mut self, model: &Model, now: Instant) -> bool {
        let before = self.view();
        if self.flash.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.flash = None;
        }
        if self.hide_at.is_some_and(|at| now >= at) {
            self.hide_at = None;
            if self.page == View::Bar {
                self.page = View::Hidden;
            }
        }
        if self.edge.as_ref().is_some_and(|(_, at)| now >= *at) {
            let (monitor, _) = self.edge.take().unwrap();
            if !self.is_modal() && !model.hypr.fullscreen_on(&monitor) {
                self.monitor = monitor;
                self.page = View::Bar;
                self.hide_at = None;
            }
        }
        self.view() != before
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let flash = self.flash.as_ref().map(|(_, at)| *at);
        let edge = self.edge.as_ref().map(|(_, at)| *at);
        [flash, edge, self.hide_at].into_iter().flatten().min()
    }
}
