//! Everything the island knows (`Model`) and what it is showing (`Ui`).
//! Neither touches Wayland or the clock directly, so both can be tested.

use std::time::{Duration, Instant};

use jiff::civil::DateTime;

use crate::launch::{Entry, Launcher, Mode};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Workspace(i64),
    TogglePanel,
    Show(Slide),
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
    Pick(usize),
    SwitchMode(Mode),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub monitor: String,
    /// Short names of the apps on it, each once.
    pub apps: Vec<String>,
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
    Wifi {
        ssid: String,
        strength: u8,
    },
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
        let ran =
            if self.playing { now.saturating_duration_since(self.since) } else { Duration::ZERO };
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
    Power {
        plugged: bool,
        percent: u8,
    },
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
    Panel(Option<Slide>),
    Peek,
    /// The main key went down or up.
    Hold,
    Release,
    /// Try another corner radius until the next start.
    Radius(f32),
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

/// The panel shows one of these at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Music,
    Sound,
    Time,
    System,
}

impl Slide {
    const ALL: [Slide; 4] = [Slide::Music, Slide::Sound, Slide::Time, Slide::System];

    pub fn name(self) -> &'static str {
        match self {
            Slide::Music => "music",
            Slide::Sound => "sound",
            Slide::Time => "time",
            Slide::System => "system",
        }
    }

    pub fn parse(name: &str) -> Option<Slide> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The slides that have something to show.
    pub fn available(model: &Model) -> Vec<Slide> {
        let shown = |s: &Slide| match s {
            Slide::Music => model.player.is_some(),
            Slide::Sound => model.audio.is_some(),
            Slide::Time | Slide::System => true,
        };
        Self::ALL.into_iter().filter(shown).collect()
    }

    /// Rows that react to the keyboard.
    pub fn rows(self, model: &Model) -> Vec<PanelRow> {
        match self {
            Slide::Music => vec![PanelRow::Player],
            Slide::Sound => {
                let mic = model.audio.as_ref().and_then(|a| a.mic_muted);
                let mut rows = vec![PanelRow::Volume, PanelRow::Output];
                rows.extend(mic.map(|_| PanelRow::Mic));
                rows
            }
            Slide::Time => vec![],
            Slide::System => {
                let layout = (!model.hypr.layouts.is_empty()).then_some(PanelRow::Layout);
                layout.into_iter().chain(model.dnd.map(|_| PanelRow::Dnd)).collect()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelRow {
    Player,
    Volume,
    Output,
    Mic,
    Layout,
    Dnd,
}

/// What is on screen right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Hidden,
    /// Workspaces, while the main key is held.
    Workspaces,
    Bar,
    Flash,
    Panel,
    Launcher,
}

const DWELL: Duration = Duration::from_millis(120);
const GRACE: Duration = Duration::from_millis(350);
const PEEK: Duration = Duration::from_millis(3000);
/// Long enough that ordinary shortcuts do not make the island appear.
const HOLD: Duration = Duration::from_millis(220);
const LINGER: Duration = Duration::from_millis(500);
/// In case the release never arrives, as when the screen locks.
const HOLD_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Ui {
    /// Name of the monitor the island is on.
    pub monitor: String,
    pub launcher: Launcher,
    /// The last slide shown. It may be unavailable, see `slide()`.
    slide: Slide,
    row: usize,
    page: View,
    flash: Option<(Flash, Instant)>,
    /// The pointer rests on the screen edge since then.
    edge: Option<(String, Instant)>,
    /// Hide the bar at this time, unless the pointer returns.
    hide_at: Option<Instant>,
    held: bool,
    /// Show the workspaces at this time, if the key is still held.
    workspaces_at: Option<Instant>,
    /// Workspaces are visible until then.
    workspaces: Option<Instant>,
}

impl Ui {
    pub fn new(launcher: Launcher) -> Self {
        Ui {
            monitor: String::new(),
            launcher,
            slide: Slide::Time,
            row: 0,
            page: View::Hidden,
            flash: None,
            edge: None,
            hide_at: None,
            held: false,
            workspaces_at: None,
            workspaces: None,
        }
    }

    pub fn view(&self) -> View {
        match (self.page, &self.flash) {
            (View::Panel | View::Launcher, _) => self.page,
            _ if self.workspaces.is_some() => View::Workspaces,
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
        let Some(monitor) = model.hypr.focused() else {
            return;
        };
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
            Command::Panel(slide) => {
                let slide = slide.unwrap_or(self.slide(model));
                if self.page == View::Panel && self.slide(model) == slide {
                    return self.close();
                }
                if self.page != View::Panel {
                    self.open(View::Panel, monitor);
                }
                self.show_slide(slide);
            }
            Command::Peek => {
                if self.page == View::Bar {
                    return self.close();
                }
                self.open(View::Bar, monitor);
                self.hide_at = Some(now + PEEK);
            }
            Command::Hold => {
                self.held = true;
                self.workspaces_at = Some(now + HOLD);
            }
            Command::Release => {
                self.held = false;
                self.workspaces_at = None;
                if self.workspaces.is_some() {
                    self.workspaces = Some(now + LINGER);
                }
            }
            Command::Radius(_) | Command::Quit => {}
        }
    }

    /// Switching workspaces with the key held shows them at once.
    pub fn workspace_changed(&mut self, model: &Model, now: Instant) {
        if self.held || self.workspaces.is_some() {
            self.show_workspaces(model, now);
        }
    }

    fn show_workspaces(&mut self, model: &Model, now: Instant) {
        self.workspaces_at = None;
        if self.is_modal() {
            return;
        }
        // Follow the focus from monitor to monitor.
        if let Some(monitor) = model.hypr.focused() {
            self.monitor = monitor.name.clone();
        }
        self.flash = None;
        self.workspaces = Some(now + if self.held { HOLD_LIMIT } else { LINGER });
    }

    fn open(&mut self, page: View, monitor: String) {
        // Growing out of a visible island keeps it where it is.
        if self.view() == View::Hidden || page != View::Panel {
            self.monitor = monitor;
        }
        self.page = page;
        self.workspaces = None;
        self.workspaces_at = None;
        self.flash = None;
        self.hide_at = None;
        self.edge = None;
        self.row = 0;
    }

    /// The slide on show, or the clock if the wanted one has nothing to show.
    pub fn slide(&self, model: &Model) -> Slide {
        let there = Slide::available(model).contains(&self.slide);
        if there { self.slide } else { Slide::Time }
    }

    /// The focused row of the slide.
    pub fn row(&self, model: &Model) -> Option<PanelRow> {
        let rows = self.slide(model).rows(model);
        rows.get(self.row.min(rows.len().saturating_sub(1))).copied()
    }

    /// Open the panel at a slide, or go there.
    pub fn show_slide(&mut self, slide: Slide) {
        if self.page != View::Panel {
            self.open(View::Panel, self.monitor.clone());
        }
        self.slide = slide;
        self.row = 0;
    }

    /// Go some slides forwards or backwards, around the end.
    pub fn turn(&mut self, by: i32, model: &Model) {
        let slides = Slide::available(model);
        let at = slides.iter().position(|s| *s == self.slide(model)).unwrap_or(0);
        self.show_slide(slides[(at as i32 + by).rem_euclid(slides.len() as i32) as usize]);
    }

    pub fn step_row(&mut self, by: i32, model: &Model) {
        let rows = self.slide(model).rows(model).len();
        if rows > 0 {
            let at = self.row.min(rows - 1) as i32;
            self.row = (at + by).rem_euclid(rows as i32) as usize;
        }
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
        self.workspaces = None;
    }

    /// Let time pass. Returns whether anything visible changed.
    pub fn tick(&mut self, model: &Model, now: Instant) -> bool {
        let before = self.view();
        if self.flash.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.flash = None;
        }
        if self.workspaces.is_some_and(|until| now >= until) {
            self.workspaces = None;
        }
        if self.workspaces_at.is_some_and(|at| now >= at) {
            self.show_workspaces(model, now);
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
        [flash, edge, self.hide_at, self.workspaces_at, self.workspaces].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::History;
    use jiff::civil::date;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn model(fullscreen: bool) -> Model {
        let mut m = Model::new(date(2026, 12, 31).at(12, 0, 0, 0), 0);
        let monitor = |name: &str, focused, fullscreen| Monitor {
            name: name.into(),
            focused,
            workspace: 1,
            fullscreen,
        };
        m.hypr.monitors = vec![monitor("a", true, fullscreen), monitor("b", false, false)];
        m.hypr.layouts = vec!["us".into(), "bg".into()];
        m
    }

    fn ui() -> (Ui, Instant) {
        (Ui::new(Launcher::new(History::default())), Instant::now())
    }

    fn audio(volume: f32) -> Audio {
        Audio { volume, sink: "s".into(), mic_muted: Some(false), ..Audio::default() }
    }

    #[test]
    fn hover_needs_a_moment_and_leaving_has_grace() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.edge_enter("b", t);
        ui.tick(&m, t + MS(100));
        assert_eq!(ui.view(), View::Hidden);
        ui.tick(&m, t + MS(130));
        assert_eq!((ui.view(), ui.monitor.as_str()), (View::Bar, "b"));
        ui.island_leave(t + MS(200));
        ui.island_enter();
        ui.tick(&m, t + MS(2000));
        assert_eq!(ui.view(), View::Bar);
        ui.island_leave(t + MS(2000));
        ui.tick(&m, t + MS(2400));
        assert_eq!(ui.view(), View::Hidden);
        assert_eq!(ui.next_deadline(), None);
    }

    #[test]
    fn brushing_the_edge_does_nothing() {
        let (mut ui, t) = ui();
        ui.edge_enter("a", t);
        ui.edge_leave();
        ui.tick(&model(false), t + MS(500));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn a_flash_returns_to_what_was_there() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Peek, &m, t);
        ui.show_flash(Flash::Volume, &m, t);
        assert_eq!(ui.view(), View::Flash);
        ui.tick(&m, t + MS(1400));
        assert_eq!(ui.view(), View::Bar);
        ui.tick(&m, t + MS(3100));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn modal_views_are_not_interrupted() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Launch(Mode::Apps), &m, t);
        ui.show_flash(Flash::Volume, &m, t);
        ui.command(Command::Hold, &m, t);
        ui.tick(&m, t + MS(600));
        assert_eq!(ui.view(), View::Launcher);
        // The same command closes it, another one switches.
        ui.command(Command::Launch(Mode::Pdf), &m, t);
        assert_eq!((ui.view(), ui.launcher.mode()), (View::Launcher, Mode::Pdf));
        ui.command(Command::Launch(Mode::Pdf), &m, t);
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn fullscreen_windows_are_left_alone() {
        let (mut ui, t) = ui();
        let m = model(true);
        ui.edge_enter("a", t);
        ui.tick(&m, t + MS(500));
        ui.show_flash(Flash::Track, &m, t);
        assert_eq!(ui.view(), View::Hidden);
        ui.show_flash(Flash::Volume, &m, t);
        assert_eq!(ui.view(), View::Flash);
        ui.command(Command::Launch(Mode::Apps), &m, t);
        assert_eq!(ui.view(), View::Launcher);
    }

    #[test]
    fn holding_the_key_shows_workspaces() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Hold, &m, t);
        ui.command(Command::Release, &m, t + MS(100));
        ui.tick(&m, t + MS(400));
        assert_eq!(ui.view(), View::Hidden, "a quick shortcut stays quiet");

        ui.command(Command::Hold, &m, t);
        ui.tick(&m, t + MS(230));
        assert_eq!(ui.view(), View::Workspaces);
        ui.command(Command::Release, &m, t + MS(1000));
        ui.tick(&m, t + MS(1400));
        assert_eq!(ui.view(), View::Workspaces, "it lingers");
        ui.tick(&m, t + MS(1600));
        assert_eq!(ui.view(), View::Hidden);

        // Without the release it still goes away.
        ui.command(Command::Hold, &m, t);
        ui.workspace_changed(&m, t);
        assert_eq!(ui.view(), View::Workspaces);
        ui.tick(&m, t + MS(6000));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn slides_skip_what_is_missing() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        ui.command(Command::Panel(None), &m, t);
        assert_eq!((ui.view(), ui.slide(&m), ui.row(&m)), (View::Panel, Slide::Time, None));
        ui.turn(1, &m);
        assert_eq!(ui.slide(&m), Slide::System);
        ui.turn(1, &m);
        assert_eq!(ui.slide(&m), Slide::Time, "no player and no audio yet");
        m.audio = Some(audio(0.5));
        ui.turn(-1, &m);
        assert_eq!((ui.slide(&m), ui.row(&m)), (Slide::Sound, Some(PanelRow::Volume)));
        ui.step_row(-1, &m);
        assert_eq!(ui.row(&m), Some(PanelRow::Mic));
        // The microphone is unplugged, then all audio goes away.
        m.audio.as_mut().unwrap().mic_muted = None;
        assert_eq!(ui.row(&m), Some(PanelRow::Output));
        m.audio = None;
        assert_eq!((ui.slide(&m), ui.row(&m)), (Slide::Time, None));
    }

    #[test]
    fn slide_commands_open_switch_and_close() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.audio = Some(audio(0.5));
        ui.command(Command::Panel(Some(Slide::Sound)), &m, t);
        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        assert_eq!((ui.view(), ui.slide(&m)), (View::Panel, Slide::System));
        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        assert_eq!(ui.view(), View::Hidden);
        // It reopens where it was.
        ui.command(Command::Panel(None), &m, t);
        assert_eq!((ui.view(), ui.slide(&m)), (View::Panel, Slide::System));
    }

    #[test]
    fn a_workspace_change_without_the_key_is_silent() {
        let (mut ui, t) = ui();
        ui.workspace_changed(&model(false), t);
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn first_values_never_flash() {
        let mut m = model(false);
        assert_eq!(m.apply(Event::Audio(Some(audio(0.5)))), None);
        assert_eq!(m.apply(Event::Audio(Some(audio(0.5)))), None);
        assert_eq!(m.apply(Event::Audio(Some(audio(0.55)))), Some(Flash::Volume));
        // Another output has its own volume, which is not a change.
        let other = Audio { sink: "t".into(), ..audio(0.9) };
        assert_eq!(m.apply(Event::Audio(Some(other))), None);
        assert_eq!(m.apply(Event::Dnd(Some(true))), None);
        assert_eq!(m.apply(Event::Dnd(Some(false))), Some(Flash::Dnd(false)));
        assert_eq!(m.apply(Event::Brightness(0.5)), None);
        assert_eq!(m.apply(Event::Brightness(0.6)), Some(Flash::Brightness(0.6)));
    }

    #[test]
    fn low_battery_warns_once_per_step() {
        let mut m = model(false);
        let mut at = |percent, plugged| {
            let b = Battery { percent, plugged, charging: plugged, minutes: None };
            m.apply(Event::Battery(Some(b)))
        };
        assert_eq!(at(20, false), None);
        assert_eq!(at(15, false), Some(Flash::BatteryLow(15)));
        assert_eq!(at(14, false), None);
        assert_eq!(at(10, false), Some(Flash::BatteryLow(10)));
        assert_eq!(at(10, true), Some(Flash::Power { plugged: true, percent: 10 }));
        assert_eq!(at(16, true), None);
        assert_eq!(at(16, false), Some(Flash::Power { plugged: false, percent: 16 }));
        assert_eq!(at(15, false), Some(Flash::BatteryLow(15)));
    }

    #[test]
    fn signal_strength_is_not_news() {
        let mut m = model(false);
        let wifi = |strength| Some(Net::Wifi { ssid: "x".into(), strength });
        assert_eq!(m.apply(Event::Net(wifi(50))), None);
        assert_eq!(m.apply(Event::Net(wifi(80))), None);
        assert_eq!(m.apply(Event::Net(Some(Net::Offline))), Some(Flash::Net));
        assert_eq!(m.apply(Event::Net(wifi(80))), Some(Flash::Net));
    }

    #[test]
    fn playback_position_advances_only_while_playing() {
        let t = Instant::now();
        let mut p = Player {
            title: "x".into(),
            artist: String::new(),
            album: String::new(),
            playing: true,
            length: Duration::from_secs(100),
            position: Duration::from_secs(90),
            since: t,
        };
        assert_eq!(p.position_at(t + MS(5000)).as_secs(), 95);
        assert_eq!(p.position_at(t + MS(50000)).as_secs(), 100);
        p.playing = false;
        assert_eq!(p.position_at(t + MS(5000)).as_secs(), 90);
    }
}
