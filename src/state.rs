//! Everything the island knows (`Model`) and what it is showing (`Ui`).
//! Neither touches Wayland or the clock directly, so both can be tested.

use std::time::{Duration, Instant};

use jiff::{
    ToSpan,
    civil::{Date, DateTime},
};

use crate::{
    launch::{Entry, Launcher, Mode},
    render::scene::Border,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Go to the workspace of this name.
    Workspace(String),
    Show(Slide),
    /// The volume slider. Pressing it sets the volume, dragging changes it.
    VolumeSlider,
    /// By this many percent.
    VolumeStep(i32),
    ToggleMute,
    Mute(bool),
    CycleSink(i32),
    ToggleMic,
    ToggleDnd,
    CycleLayout,
    /// Switch to this layout.
    Layout(usize),
    PlayPause,
    Next,
    Previous,
    /// The progress line of the player.
    SeekSlider,
    /// By this many seconds.
    SeekStep(i64),
    /// Start, pause or continue the timer.
    ToggleTimer,
    /// Make it longer or shorter by this many minutes.
    TimerStep(i32),
    StopTimer,
    /// Turn the calendar by this many months.
    TurnMonth(i32),
    /// Start the full tool behind the slide.
    OpenTool,
    Pick(usize),
    SwitchMode(Mode),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    /// What identifies it. Only numbered ones have an id as well.
    pub name: String,
    pub monitor: String,
    /// Short names of the apps on it, each once.
    pub apps: Vec<String>,
    /// An app here that wants attention, while nobody is looking.
    pub urgent: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub focused: bool,
    pub workspace: String,
    pub fullscreen: bool,
}

/// A window out of sight that wants attention.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// Its address.
    pub window: String,
    pub app: String,
    /// The name of the workspace or scratchpad it is on.
    pub workspace: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hypr {
    pub workspaces: Vec<Workspace>,
    pub monitors: Vec<Monitor>,
    /// The latest is last.
    pub calls: Vec<Call>,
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

    /// The volume after stepping by whole percents. Larger steps land on
    /// multiples of themselves: 63% goes to 65% or 60%.
    pub fn stepped(&self, by: i32) -> f32 {
        let (at, size) = (self.percent(), by.abs().max(1));
        let to = if by > 0 {
            (at.div_euclid(size) + 1) * size
        } else {
            (at - 1).div_euclid(size) * size
        };
        self.limited(to as f32 / 100.0)
    }

    /// Nothing here goes past 100%, but a volume that something else set
    /// higher is not yanked down either.
    pub fn limited(&self, to: f32) -> f32 {
        if to > self.volume { to.min(self.volume.max(1.0)) } else { to.max(0.0) }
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

/// A timer can be shortened to this many seconds, and no further.
const TIMER_MIN: i64 = 60;
const TIMER_MAX: i64 = 24 * 3600 - 1;

impl Timer {
    /// Seconds left at a Unix time.
    pub fn left(&self, unix: i64) -> Option<i64> {
        match self {
            Timer::Running(end) => Some((end - unix).max(0)),
            Timer::Paused(left) => Some(*left),
            Timer::Done => None,
        }
    }

    /// Paused if it was running, and the other way round.
    pub fn toggled(&self, unix: i64) -> Timer {
        match self {
            Timer::Running(end) => Timer::Paused((end - unix).max(0)),
            Timer::Paused(left) => Timer::Running(unix + left),
            Timer::Done => Timer::Done,
        }
    }

    /// Longer or shorter by some minutes.
    pub fn stepped(&self, minutes: i32, unix: i64) -> Timer {
        let Some(left) = self.left(unix) else { return self.clone() };
        // One that is almost over does not get longer by making it shorter.
        let least = TIMER_MIN.min(left);
        let to = (left + minutes as i64 * 60).clamp(least, TIMER_MAX.max(left));
        match self {
            Timer::Paused(_) => Timer::Paused(to),
            _ => Timer::Running(unix + to),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// What the player calls this track. Empty if it cannot seek.
    pub id: String,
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
    /// Sound goes somewhere else now.
    Output,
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
    /// Started, paused or continued from here.
    Timer,
    TimerDone,
    /// An app on a workspace that is not on screen wants attention.
    Urgent {
        app: String,
        workspace: String,
        /// How many others began at the same moment.
        more: usize,
    },
    /// Something could not be started.
    Failed(String),
}

impl Flash {
    pub fn lasts(&self) -> Duration {
        Duration::from_millis(match self {
            Flash::Volume | Flash::Brightness(_) | Flash::Mic(_) | Flash::Layout => 1300,
            Flash::Output | Flash::Dnd(_) | Flash::Power { .. } | Flash::Net => 1800,
            Flash::Timer => 1800,
            Flash::Track | Flash::Urgent { .. } => 2800,
            Flash::BatteryLow(_) | Flash::TimerDone | Flash::Failed(_) => 6000,
        })
    }

    /// Whether the bar shows this anyway. Then it stays, rather than turning
    /// into something else under the pointer.
    fn on_bar(&self) -> bool {
        matches!(
            self,
            Flash::Volume
                | Flash::Layout
                | Flash::Dnd(_)
                | Flash::Power { .. }
                | Flash::Net
                | Flash::Track
                | Flash::Timer
        )
    }

    /// Only answers to a key press and warnings may cover a fullscreen window.
    fn over_fullscreen(&self) -> bool {
        !matches!(
            self,
            Flash::Track | Flash::Net | Flash::Power { .. } | Flash::Output | Flash::Urgent { .. }
        )
    }

    /// Warnings wait for their turn instead of getting lost.
    fn is_warning(&self) -> bool {
        matches!(self, Flash::BatteryLow(_) | Flash::TimerDone | Flash::Failed(_))
    }

    /// Whether a warning that had to wait is still worth showing.
    fn still_true(&self, model: &Model) -> bool {
        match self {
            Flash::BatteryLow(_) => model.battery.as_ref().is_some_and(|b| !b.plugged),
            Flash::TimerDone => model.timer == Some(Timer::Done),
            _ => true,
        }
    }

    /// Whether a slide of the panel shows this anyway.
    fn on_slide(&self, slide: Slide) -> bool {
        match self {
            Flash::Volume | Flash::Mic(_) | Flash::Output => slide == Slide::Sound,
            Flash::Layout | Flash::Dnd(_) => slide == Slide::System,
            Flash::Net | Flash::Power { .. } => slide == Slide::System,
            Flash::Track => slide == Slide::Music,
            Flash::Timer => slide == Slide::Time,
            _ => false,
        }
    }

    /// Whether this answers a key press, so it belongs even in the launcher.
    fn is_answer(&self) -> bool {
        matches!(
            self,
            Flash::Volume
                | Flash::Mic(_)
                | Flash::Brightness(_)
                | Flash::Layout
                | Flash::Dnd(_)
                | Flash::Timer
        )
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
    /// Something that was asked for did not work.
    Failed(String),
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
    /// Change the volume by this many percent.
    Volume(i32),
    ToggleMute,
    ToggleMic,
    ToggleTimer,
    /// Try another corner radius until the next start.
    Radius(f32),
    /// Try another outline until the next start.
    Border(Border),
    Quit,
}

/// A volume set here. The sound server confirms it a little later, and may
/// report older values until then.
#[derive(Debug)]
struct Wanted {
    volume: f32,
    sink: String,
    set: Instant,
    heard: Option<f32>,
}

/// Trust the server again this long after the last change made here.
const QUIET: Duration = Duration::from_millis(350);
/// Or after this long, if it never got there.
const GIVE_UP: Duration = Duration::from_millis(2000);

impl Wanted {
    fn until(&self) -> Instant {
        let there = self.heard.is_some_and(|v| (v - self.volume).abs() < 0.006);
        self.set + if there { QUIET } else { GIVE_UP }
    }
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
    /// Where the progress line is being dragged to.
    pub seeking: Option<Duration>,
    wanted: Option<Wanted>,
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
            seeking: None,
            wanted: None,
            warned: 100,
        }
    }

    pub fn timer_left(&self) -> Option<i64> {
        self.timer.as_ref()?.left(self.unix)
    }

    /// Set the volume here at once, before the sound server knows.
    pub fn set_volume(&mut self, to: f32, now: Instant) {
        if let Some(audio) = &mut self.audio {
            audio.volume = to;
            let heard = self.wanted.take().and_then(|w| w.heard);
            self.wanted = Some(Wanted { volume: to, sink: audio.sink.clone(), set: now, heard });
        }
    }

    /// Go back to what the server says once it had time to catch up.
    pub fn settle_volume(&mut self, now: Instant) {
        if self.wanted.as_ref().is_some_and(|w| now >= w.until()) {
            let heard = self.wanted.take().and_then(|w| w.heard);
            if let (Some(audio), Some(heard)) = (&mut self.audio, heard) {
                audio.volume = heard;
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.wanted.as_ref().map(Wanted::until)
    }

    /// Keep a volume set here in place of older ones the server still sends.
    fn reconcile(&mut self, mut new: Audio) -> Audio {
        match &mut self.wanted {
            Some(w) if w.sink == new.sink => {
                w.heard = Some(new.volume);
                new.volume = w.volume;
            }
            _ => self.wanted = None,
        }
        new
    }

    /// Playback position to show.
    pub fn position(&self) -> Duration {
        let at = |p: &Player| p.position_at(self.instant);
        self.seeking.or(self.player.as_ref().map(at)).unwrap_or_default()
    }

    /// Store news and say whether it deserves a flash. The first value from a
    /// source never does: that is just startup.
    pub fn apply(&mut self, event: Event) -> Option<Flash> {
        match event {
            Event::Hypr(new) => {
                let changed = !self.hypr.layouts.is_empty()
                    && self.hypr.layouts == new.layouts
                    && self.hypr.layout != new.layout;
                let old = std::mem::replace(&mut self.hypr, new);
                if changed {
                    return Some(Flash::Layout);
                }
                // Quiet means quiet. The workspaces still show it.
                if self.dnd == Some(true) {
                    return None;
                }
                let known = |c: &Call| old.calls.iter().any(|o| o.window == c.window);
                let mut fresh = self.hypr.calls.iter().rev().filter(|c| !known(c));
                let Call { app, workspace, .. } = fresh.next()?.clone();
                Some(Flash::Urgent { app, workspace, more: fresh.count() })
            }
            Event::Audio(new) => {
                let new = new.map(|a| self.reconcile(a));
                let old = std::mem::replace(&mut self.audio, new);
                let (old, new) = (old?, self.audio.as_ref()?);
                if old.sink != new.sink {
                    return Some(Flash::Output);
                }
                if old.percent() != new.percent() || old.muted != new.muted {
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
                // A battery that is low from the start deserves a warning too.
                if old.is_some_and(|old| old.plugged != new.plugged) {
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
            Event::Entries(..) | Event::Command(_) | Event::Failed(_) => None,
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
    pub const ALL: [Slide; 4] = [Slide::Music, Slide::Sound, Slide::Time, Slide::System];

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

    /// Whether there is something to show. Without a player, the music slide
    /// only appears when asked for.
    pub fn is_available(self, model: &Model) -> bool {
        match self {
            Slide::Music => model.player.is_some(),
            Slide::Sound => model.audio.is_some(),
            Slide::Time | Slide::System => true,
        }
    }

    /// Items that react to the keyboard, by row and column.
    pub fn items(self, model: &Model) -> Vec<Vec<PanelItem>> {
        let rows = match self {
            Slide::Music => vec![vec![PanelItem::Player]],
            Slide::Sound => {
                let Some(audio) = &model.audio else { return vec![] };
                let mic = audio.mic_muted.map(|_| PanelItem::Mic);
                let below = [Some(PanelItem::Output), mic].into_iter().flatten().collect();
                vec![vec![PanelItem::Volume], below]
            }
            Slide::Time => vec![vec![PanelItem::Calendar], vec![PanelItem::Timer]],
            Slide::System => {
                let layout = (model.hypr.layouts.len() > 1).then_some(PanelItem::Layout);
                let dnd = model.dnd.map(|_| PanelItem::Dnd);
                vec![[layout, dnd].into_iter().flatten().collect()]
            }
        };
        rows.into_iter().filter(|row| !row.is_empty()).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelItem {
    Player,
    Volume,
    Output,
    Mic,
    Calendar,
    Timer,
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
/// For this long after closing, a resting pointer does not open the bar.
const REARM: Duration = Duration::from_secs(1);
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
    /// The last slide shown.
    slide: Slide,
    item: Option<PanelItem>,
    /// Months the calendar is away from today.
    months: i32,
    /// Minutes that the next timer will run.
    pub minutes: u32,
    page: View,
    flash: Option<(Flash, Instant)>,
    /// Warnings that wait until they can be seen.
    waiting: Vec<Flash>,
    /// News shown in the frame of the panel or the launcher.
    echo: Option<(Flash, Instant)>,
    /// The bar shows the volume gauge until then.
    adjusting: Option<Instant>,
    /// The pointer moved onto the workspaces, which stay for as long.
    pinned: bool,
    /// When the island was last put away on purpose.
    closed: Option<Instant>,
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
            item: None,
            months: 0,
            minutes: 60,
            page: View::Hidden,
            flash: None,
            waiting: Vec::new(),
            echo: None,
            adjusting: None,
            pinned: false,
            closed: None,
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

    pub fn echo(&self) -> Option<&Flash> {
        self.echo.as_ref().map(|(f, _)| f)
    }

    /// Whether the island should own the keyboard and see outside clicks.
    pub fn is_modal(&self) -> bool {
        matches!(self.page, View::Panel | View::Launcher)
    }

    // ---- Pointer ----

    /// The pointer came to the edge of the screen, or moved along it.
    pub fn edge_enter(&mut self, monitor: &str, moved: bool, now: Instant) {
        // When the island goes away below a pointer at the edge, the edge
        // gets it back. That is no wish to see the bar again.
        let left_over = self.closed.is_some_and(|at| now < at + REARM);
        if self.edge.is_none() && (moved || !left_over) {
            self.edge = Some((monitor.to_owned(), now + DWELL));
        }
    }

    /// The edge of a monitor no longer notices the pointer.
    pub fn edge_gone(&mut self, monitor: &str, now: Instant) {
        let on = self.edge.as_ref().map_or(self.monitor.as_str(), |(name, _)| name);
        if on == monitor {
            self.edge_leave(now);
        }
    }

    pub fn edge_leave(&mut self, now: Instant) {
        self.edge = None;
        // The bar can be narrower than the edge that opened it. Entering the
        // bar right after this keeps it.
        if self.page == View::Bar && self.hide_at.is_none() {
            self.hide_at = Some(now + GRACE);
        }
    }

    pub fn island_enter(&mut self) {
        self.hide_at = None;
    }

    /// The pointer moved on the island. Merely appearing below a resting
    /// pointer does not count.
    pub fn island_hover(&mut self) {
        self.pinned = self.view() == View::Workspaces;
    }

    pub fn island_leave(&mut self, now: Instant) {
        if self.page == View::Bar {
            self.hide_at = Some(now + GRACE);
        }
        if std::mem::take(&mut self.pinned)
            && let Some(until) = &mut self.workspaces
        {
            *until = now + GRACE;
        }
    }

    /// Whether the pointer goes through to the windows below. A notice must
    /// not catch a click that was meant for a browser tab.
    pub fn is_ghost(&self) -> bool {
        self.view() == View::Flash && self.page == View::Hidden
    }

    // ---- Notices ----

    /// Show a warning as soon as there is a monitor to show it on.
    pub fn warn(&mut self, warning: Flash) {
        // A newer one of the same kind replaces the old one.
        let kind = std::mem::discriminant(&warning);
        self.waiting.retain(|w| std::mem::discriminant(w) != kind);
        self.waiting.push(warning);
    }

    /// Put away the notice. A warning gets another chance.
    fn drop_flash(&mut self) {
        if let Some((flash, _)) = self.flash.take()
            && flash.is_warning()
        {
            self.waiting.insert(0, flash);
        }
    }

    pub fn show_flash(&mut self, flash: Flash, model: &Model, now: Instant) {
        // One warning at a time, and none behind something else.
        let shown = self.flash().is_some_and(Flash::is_warning);
        if flash.is_warning() && (shown || self.is_modal() || self.workspaces.is_some()) {
            return self.warn(flash);
        }
        if self.is_modal() {
            if match self.page {
                View::Panel => !flash.on_slide(self.slide),
                _ => flash.is_answer(),
            } {
                let until = now + flash.lasts();
                self.echo = Some((flash, until));
            }
            return;
        }
        if self.page == View::Bar && flash.on_bar() {
            if flash == Flash::Volume {
                self.volume_changed(now);
            }
            if let Some(at) = &mut self.hide_at {
                *at = (*at).max(now + flash.lasts());
            }
            return;
        }
        let monitor = model.hypr.focused();
        let covered = |m: &Monitor| m.fullscreen && !flash.over_fullscreen();
        let Some(monitor) = monitor.filter(|m| !covered(m)) else {
            if flash.is_warning() {
                self.warn(flash);
            }
            return;
        };
        if self.page == View::Hidden {
            self.monitor = monitor.name.clone();
        }
        // Something short may interrupt a warning, which then starts over.
        self.drop_flash();
        let until = now + flash.lasts();
        self.flash = Some((flash, until));
    }

    /// The volume changed, by whatever means.
    pub fn volume_changed(&mut self, now: Instant) {
        if self.page == View::Bar {
            self.adjusting = Some(now + Flash::Volume.lasts());
        }
        if let Some((flash @ Flash::Volume, until)) = &mut self.flash {
            *until = now + flash.lasts();
        }
    }

    /// Whether the bar shows the volume in full.
    pub fn adjusting(&self) -> bool {
        self.adjusting.is_some()
    }

    // ---- Commands ----

    pub fn command(&mut self, command: Command, model: &Model, now: Instant) {
        let monitor = model.hypr.focused().map(|m| m.name.clone()).unwrap_or_default();
        match command {
            Command::Launch(mode) => {
                if self.page == View::Launcher && self.launcher.mode() == mode {
                    return self.close(now);
                }
                self.open(View::Launcher, monitor);
                self.launcher.open(mode);
            }
            Command::Panel(slide) => {
                let last = if self.slide.is_available(model) { self.slide } else { Slide::Time };
                let slide =
                    slide.unwrap_or(if self.page == View::Panel { self.slide } else { last });
                if self.page == View::Panel && self.slide == slide {
                    return self.close(now);
                }
                if self.page != View::Panel {
                    self.open(View::Panel, monitor);
                }
                self.show_slide(slide);
            }
            Command::Peek => {
                if self.page == View::Bar {
                    return self.dismiss(now);
                }
                self.open(View::Bar, monitor);
                self.hide_at = Some(now + PEEK);
            }
            Command::Hold => {
                self.held = true;
                if self.workspaces.is_some() {
                    // Still there from last time, so just stay.
                    self.workspaces = Some(now + HOLD_LIMIT);
                } else {
                    self.workspaces_at = Some(now + HOLD);
                }
            }
            Command::Release => {
                self.held = false;
                self.workspaces_at = None;
                if self.workspaces.is_some() {
                    self.workspaces = Some(now + LINGER);
                }
            }
            // Up to the shell.
            _ => {}
        }
    }

    /// The focus went to another workspace or monitor.
    pub fn workspace_changed(&mut self, model: &Model, now: Instant) {
        // Typing now is meant for the windows there.
        if self.is_modal() {
            self.close(now);
        }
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
        if let Some(monitor) = model.hypr.focused().filter(|m| m.name != self.monitor) {
            self.monitor = monitor.name.clone();
            // The pointer is not on the bar there.
            self.page = View::Hidden;
            self.pinned = false;
        }
        self.drop_flash();
        self.workspaces = Some(now + if self.held { HOLD_LIMIT } else { LINGER });
    }

    fn open(&mut self, page: View, monitor: String) {
        // Growing out of a visible island keeps it where it is.
        if self.view() == View::Hidden || page != View::Panel {
            self.monitor = monitor;
        }
        self.clear();
        self.page = page;
        self.edge = None;
        self.item = None;
        self.months = 0;
    }

    pub fn close(&mut self, now: Instant) {
        self.clear();
        self.page = View::Hidden;
        self.closed = Some(now);
    }

    /// Close because someone asked for it. A warning on show has been seen then.
    pub fn dismiss(&mut self, now: Instant) {
        self.flash = None;
        self.close(now);
    }

    /// Put away everything that is on show.
    fn clear(&mut self) {
        self.drop_flash();
        self.echo = None;
        self.adjusting = None;
        self.pinned = false;
        self.hide_at = None;
        self.workspaces = None;
        self.workspaces_at = None;
    }

    // ---- Panel ----

    pub fn slide(&self) -> Slide {
        self.slide
    }

    /// The slides to page through, and the current one in any case.
    pub fn slides(&self, model: &Model) -> Vec<Slide> {
        let listed = |s: &Slide| *s == self.slide || s.is_available(model);
        Slide::ALL.into_iter().filter(listed).collect()
    }

    /// Open the panel at a slide, or go there.
    pub fn show_slide(&mut self, slide: Slide) {
        if self.page != View::Panel {
            self.open(View::Panel, self.monitor.clone());
        }
        self.slide = slide;
        self.item = None;
        self.months = 0;
        self.echo = None;
    }

    /// Go some slides forwards or backwards, around the end.
    pub fn turn(&mut self, by: i32, model: &Model) {
        let slides = self.slides(model);
        let at = slides.iter().position(|s| *s == self.slide).unwrap_or(0);
        self.show_slide(slides[(at as i32 + by).rem_euclid(slides.len() as i32) as usize]);
    }

    /// The focused item of the slide.
    pub fn item(&self, model: &Model) -> Option<PanelItem> {
        let items = self.slide.items(model);
        let there = |item: &PanelItem| items.iter().flatten().any(|i| i == item);
        self.item.filter(there).or(items.first().map(|row| row[0]))
    }

    pub fn focus(&mut self, item: PanelItem) {
        self.item = Some(item);
    }

    /// Move the focus on a slide, stopping at the ends. On a slide with only
    /// one row, up and down also go left and right.
    pub fn step_item(&mut self, across: i32, down: i32, model: &Model) {
        let items = self.slide.items(model);
        let Some(item) = self.item(model) else { return };
        let row = items.iter().position(|r| r.contains(&item)).unwrap_or(0);
        let col = items[row].iter().position(|i| *i == item).unwrap_or(0);
        let step =
            |at: usize, by: i32, len: usize| at.saturating_add_signed(by as isize).min(len - 1);
        let next = if down != 0 && items.len() > 1 {
            let next = &items[step(row, down, items.len())];
            next[col.min(next.len() - 1)]
        } else {
            items[row][step(col, across + down, items[row].len())]
        };
        self.item = Some(next);
    }

    /// The first day of the month the calendar shows.
    pub fn month(&self, model: &Model) -> Date {
        let first = model.now.date().first_of_month();
        first.saturating_add(self.months.months())
    }

    /// Turn the calendar by some months, or back to today with 0.
    pub fn turn_month(&mut self, by: i32) {
        self.months = if by == 0 { 0 } else { self.months + by };
    }

    /// Change how long the next timer will run. Larger steps land on multiples
    /// of themselves, as for the volume.
    pub fn step_minutes(&mut self, by: i32) {
        let (at, size) = (self.minutes as i32, by.abs().max(1));
        let to = if by > 0 { (at / size + 1) * size } else { (at - 1).div_euclid(size) * size };
        self.minutes = to.clamp(1, 24 * 60 - 1) as u32;
    }

    // ---- Time ----

    /// Let time pass. Returns whether anything visible changed.
    pub fn tick(&mut self, model: &Model, now: Instant) -> bool {
        let before = self.view();
        let over = |until: &mut Instant| now >= *until;
        self.echo.take_if(|(_, until)| over(until));
        self.adjusting.take_if(over);
        if !self.pinned {
            self.flash.take_if(|(_, until)| over(until));
            if self.workspaces.take_if(over).is_some() {
                // The release got lost.
                self.held = false;
            }
        }
        if self.workspaces_at.is_some_and(|at| now >= at) {
            self.show_workspaces(model, now);
        }
        if self.hide_at.is_some_and(|at| now >= at) {
            self.hide_at = None;
            if self.page == View::Bar {
                self.page = View::Hidden;
                self.adjusting = None;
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
        if matches!(self.view(), View::Hidden | View::Bar) && model.hypr.focused().is_some() {
            self.waiting.retain(|flash| flash.still_true(model));
            if !self.waiting.is_empty() {
                let flash = self.waiting.remove(0);
                self.show_flash(flash, model, now);
            }
        }
        self.view() != before
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let passing = [self.flash.as_ref().map(|(_, at)| *at), self.workspaces];
        let passing = passing.into_iter().filter(|_| !self.pinned);
        let edge = self.edge.as_ref().map(|(_, at)| *at);
        let echo = self.echo.as_ref().map(|(_, at)| *at);
        [edge, echo, self.adjusting, self.hide_at, self.workspaces_at]
            .into_iter()
            .chain(passing)
            .flatten()
            .min()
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
            workspace: "1".into(),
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
        ui.edge_enter("b", false, t);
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
        ui.edge_enter("a", false, t);
        ui.edge_leave(t);
        ui.tick(&model(false), t + MS(500));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn a_flash_returns_to_what_was_there() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Peek, &m, t);
        ui.show_flash(Flash::Brightness(0.5), &m, t);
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
        ui.edge_enter("a", false, t);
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
        let calendar = Some(PanelItem::Calendar);
        assert_eq!((ui.view(), ui.slide(), ui.item(&m)), (View::Panel, Slide::Time, calendar));
        ui.turn(1, &m);
        assert_eq!(ui.slide(), Slide::System);
        ui.turn(1, &m);
        assert_eq!(ui.slide(), Slide::Time, "no player and no audio yet");
        m.audio = Some(audio(0.5));
        ui.turn(-1, &m);
        assert_eq!(ui.slide(), Slide::Sound);
        // Asking for one by name shows it even if it is empty.
        ui.command(Command::Panel(Some(Slide::Music)), &m, t);
        assert_eq!((ui.slide(), ui.slides(&m).len()), (Slide::Music, 4));
        ui.command(Command::Panel(Some(Slide::Music)), &m, t);
        assert_eq!(ui.view(), View::Hidden, "the same shortcut closes it");
    }

    #[test]
    fn focus_moves_in_two_directions_and_stops_at_the_ends() {
        use PanelItem::*;
        let (mut ui, _) = ui();
        let mut m = model(false);
        m.audio = Some(audio(0.5));
        m.dnd = Some(false);
        ui.show_slide(Slide::Sound);
        let go = |ui: &mut Ui, across, down| {
            ui.step_item(across, down, &m);
            ui.item(&m).unwrap()
        };
        assert_eq!(go(&mut ui, 0, -1), Volume);
        assert_eq!(go(&mut ui, 0, 1), Output);
        assert_eq!(go(&mut ui, 0, 1), Output);
        assert_eq!(go(&mut ui, 1, 0), Mic);
        assert_eq!(go(&mut ui, 1, 0), Mic);
        assert_eq!(go(&mut ui, 0, -1), Volume);
        // A single row can be walked with either pair of keys.
        ui.show_slide(Slide::System);
        assert_eq!(ui.item(&m), Some(Layout));
        assert_eq!(go(&mut ui, 0, 1), Dnd);
        assert_eq!(go(&mut ui, 1, 0), Dnd);
        assert_eq!(go(&mut ui, -1, 0), Layout);

        // What is gone cannot have the focus.
        ui.show_slide(Slide::Sound);
        ui.focus(Mic);
        m.audio.as_mut().unwrap().mic_muted = None;
        assert_eq!(ui.item(&m), Some(Volume));
        m.audio = None;
        assert_eq!(ui.item(&m), None);
        ui.step_item(1, 0, &m);
        // With one layout there is nothing to choose.
        m.hypr.layouts.truncate(1);
        ui.show_slide(Slide::System);
        assert_eq!(ui.item(&m), Some(Dnd));
    }

    #[test]
    fn slide_commands_open_switch_and_close() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.audio = Some(audio(0.5));
        ui.command(Command::Panel(Some(Slide::Sound)), &m, t);
        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        assert_eq!((ui.view(), ui.slide()), (View::Panel, Slide::System));
        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        assert_eq!(ui.view(), View::Hidden);
        // It reopens where it was.
        ui.command(Command::Panel(None), &m, t);
        assert_eq!((ui.view(), ui.slide()), (View::Panel, Slide::System));
    }

    #[test]
    fn the_bar_stays_while_the_volume_changes() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.edge_enter("a", false, t);
        ui.tick(&m, t + MS(130));
        ui.island_enter();
        ui.show_flash(Flash::Volume, &m, t + MS(200));
        assert_eq!((ui.view(), ui.adjusting()), (View::Bar, true));
        ui.show_flash(Flash::Volume, &m, t + MS(1200));
        ui.tick(&m, t + MS(2000));
        assert!(ui.adjusting(), "each change keeps it open for longer");
        ui.tick(&m, t + MS(2600));
        assert_eq!((ui.view(), ui.adjusting()), (View::Bar, false));
    }

    #[test]
    fn a_bar_the_pointer_never_reached_goes_away() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.edge_enter("a", false, t);
        ui.tick(&m, t + MS(130));
        ui.edge_leave(t + MS(200));
        ui.tick(&m, t + MS(600));
        assert_eq!(ui.view(), View::Hidden);
        // Leaving the edge for the bar keeps it.
        ui.edge_enter("a", false, t + MS(1000));
        ui.tick(&m, t + MS(1130));
        ui.edge_leave(t + MS(1200));
        ui.island_enter();
        ui.tick(&m, t + MS(3000));
        assert_eq!(ui.view(), View::Bar);
    }

    #[test]
    fn closing_below_a_resting_pointer_is_final() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.show_slide(Slide::Time);
        ui.close(t);
        ui.edge_enter("a", false, t + MS(300));
        ui.tick(&m, t + MS(900));
        assert_eq!(ui.view(), View::Hidden);
        ui.edge_enter("a", true, t + MS(900));
        ui.tick(&m, t + MS(1100));
        assert_eq!(ui.view(), View::Bar, "unless the pointer moves");
    }

    #[test]
    fn warnings_wait_until_they_can_be_seen() {
        let (mut ui, t) = ui();
        let mut m = model(true);
        m.battery = Some(Battery { percent: 5, plugged: false, charging: false, minutes: None });
        // Over a fullscreen window, as this one cannot wait.
        ui.show_flash(Flash::BatteryLow(5), &m, t);
        assert_eq!(ui.flash(), Some(&Flash::BatteryLow(5)));
        // A key press comes in between.
        ui.show_flash(Flash::Volume, &m, t + MS(100));
        ui.tick(&m, t + MS(200));
        assert_eq!(ui.flash(), Some(&Flash::Volume));
        ui.tick(&m, t + MS(1500));
        assert_eq!(ui.flash(), Some(&Flash::BatteryLow(5)));
        // So does the launcher, and meanwhile the charger is plugged in.
        ui.command(Command::Launch(Mode::Apps), &m, t + MS(1600));
        ui.show_flash(Flash::Failed("x".into()), &m, t + MS(1700));
        m.battery.as_mut().unwrap().plugged = true;
        ui.close(t + MS(1800));
        ui.tick(&m, t + MS(1800));
        assert_eq!(ui.flash(), Some(&Flash::Failed("x".into())));
        ui.tick(&m, t + MS(7900));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn no_warning_replaces_another() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.battery = Some(Battery { percent: 5, plugged: false, charging: false, minutes: None });
        m.timer = Some(Timer::Done);
        ui.show_flash(Flash::BatteryLow(10), &m, t);
        ui.show_flash(Flash::TimerDone, &m, t + MS(50));
        ui.show_flash(Flash::BatteryLow(5), &m, t + MS(100));
        let mut seen = Vec::new();
        for ms in (0..20_000).step_by(100) {
            ui.tick(&m, t + MS(ms));
            if ui.flash() != seen.last() {
                seen.extend(ui.flash().cloned());
            }
        }
        assert_eq!(seen, [Flash::BatteryLow(10), Flash::TimerDone, Flash::BatteryLow(5)]);

        // Behind the workspaces nobody would see it.
        ui.command(Command::Hold, &m, t);
        ui.tick(&m, t + MS(300));
        ui.show_flash(Flash::TimerDone, &m, t + MS(400));
        ui.command(Command::Release, &m, t + MS(4000));
        ui.tick(&m, t + MS(4600));
        ui.tick(&m, t + MS(9000));
        assert_eq!(ui.flash(), Some(&Flash::TimerDone));
    }

    #[test]
    fn the_bar_waits_for_news_it_shows() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Peek, &m, t);
        ui.show_flash(Flash::Volume, &m, t + MS(2950));
        ui.tick(&m, t + MS(3500));
        assert_eq!((ui.view(), ui.adjusting()), (View::Bar, true));
        ui.tick(&m, t + MS(4300));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn another_monitor_going_fullscreen_leaves_the_bar_alone() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Peek, &m, t);
        ui.edge_gone("b", t);
        ui.tick(&m, t + MS(1000));
        assert_eq!(ui.view(), View::Bar);
        ui.island_enter();
        ui.edge_gone("a", t + MS(1000));
        ui.tick(&m, t + MS(1400));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn news_is_echoed_where_the_slide_does_not_show_it() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.show_slide(Slide::Sound);
        ui.show_flash(Flash::Volume, &m, t);
        assert_eq!(ui.echo(), None);
        ui.show_flash(Flash::Dnd(true), &m, t);
        assert_eq!(ui.echo(), Some(&Flash::Dnd(true)));
        ui.tick(&m, t + MS(1900));
        assert_eq!(ui.echo(), None);
        ui.command(Command::Launch(Mode::Apps), &m, t);
        ui.show_flash(Flash::Track, &m, t);
        assert_eq!(ui.echo(), None, "only answers to keys while searching");
        ui.show_flash(Flash::Volume, &m, t);
        assert_eq!(ui.echo(), Some(&Flash::Volume));
    }

    #[test]
    fn going_to_another_workspace_gives_the_keyboard_back() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        ui.show_slide(Slide::Time);
        ui.workspace_changed(&m, t);
        assert_eq!(ui.view(), View::Hidden);
        // The bar does not follow the focus to another monitor.
        ui.edge_enter("a", true, t);
        ui.tick(&m, t + MS(130));
        ui.command(Command::Hold, &m, t + MS(200));
        m.hypr.monitors[0].focused = false;
        m.hypr.monitors[1].focused = true;
        ui.workspace_changed(&m, t + MS(300));
        assert_eq!((ui.view(), ui.monitor.as_str()), (View::Workspaces, "b"));
        ui.command(Command::Release, &m, t + MS(400));
        ui.tick(&m, t + MS(1000));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn the_pointer_keeps_the_workspaces_open() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Hold, &m, t);
        ui.tick(&m, t + MS(230));
        ui.island_enter();
        ui.command(Command::Release, &m, t + MS(300));
        ui.island_hover();
        ui.tick(&m, t + MS(5000));
        assert_eq!(ui.view(), View::Workspaces);
        ui.island_leave(t + MS(5000));
        ui.tick(&m, t + MS(5400));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn the_calendar_leafs_through_the_years() {
        let (mut ui, _) = ui();
        let m = model(false);
        ui.show_slide(Slide::Time);
        ui.turn_month(1);
        ui.turn_month(1);
        assert_eq!(ui.month(&m), date(2027, 2, 1));
        ui.turn_month(0);
        assert_eq!(ui.month(&m), date(2026, 12, 1));
        ui.turn_month(-12);
        assert_eq!(ui.month(&m), date(2025, 12, 1));
    }

    #[test]
    fn timers_stretch_pause_and_go_on() {
        let running = Timer::Running(1000 + 600);
        assert_eq!(running.left(1000), Some(600));
        assert_eq!(running.toggled(1000), Timer::Paused(600));
        assert_eq!(Timer::Paused(600).toggled(5000), Timer::Running(5600));
        assert_eq!(running.stepped(5, 1000), Timer::Running(1000 + 900));
        assert_eq!(Timer::Paused(600).stepped(-5, 0), Timer::Paused(300));
        // It stops at a minute, and never grows from being shortened.
        assert_eq!(Timer::Paused(200).stepped(-5, 0), Timer::Paused(60));
        assert_eq!(Timer::Paused(20).stepped(-5, 0), Timer::Paused(20));
        assert_eq!(Timer::Done.stepped(5, 0), Timer::Done);
    }

    #[test]
    fn the_next_timer_moves_in_round_steps() {
        let (mut ui, _) = ui();
        let mut step = |by| {
            ui.step_minutes(by);
            ui.minutes
        };
        assert_eq!([step(5), step(1), step(5), step(-5), step(-1)], [65, 66, 70, 65, 64]);
        for _ in 0..30 {
            step(-5);
        }
        assert_eq!([step(-5), step(5), step(-1)], [1, 5, 4]);
    }

    #[test]
    fn attention_is_called_for_once() {
        let mut m = model(false);
        let hypr = |calls: &[&str]| {
            let call = |app: &&str| Call {
                window: format!("0x{app}"),
                app: app.to_string(),
                workspace: "3".into(),
            };
            Event::Hypr(Hypr { calls: calls.iter().map(call).collect(), ..model(false).hypr })
        };
        let call =
            |app: &str, more| Some(Flash::Urgent { app: app.into(), workspace: "3".into(), more });
        assert_eq!(m.apply(hypr(&[])), None);
        assert_eq!(m.apply(hypr(&["zen"])), call("zen", 0));
        assert_eq!(m.apply(hypr(&["zen"])), None);
        assert_eq!(m.apply(hypr(&["zen", "kitty"])), call("kitty", 0));
        // One that is still there is not news when the other goes.
        assert_eq!(m.apply(hypr(&["zen"])), None);
        assert_eq!(m.apply(hypr(&["zen", "kitty", "mpv"])), call("mpv", 1));
        assert_eq!(m.apply(hypr(&[])), None);
        m.dnd = Some(true);
        assert_eq!(m.apply(hypr(&["zen"])), None);
        m.dnd = Some(false);
        assert_eq!(m.apply(hypr(&["zen"])), None);
    }

    #[test]
    fn a_dismissed_warning_stays_away() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Peek, &m, t);
        let warning = Flash::Failed("x".into());
        ui.show_flash(warning.clone(), &m, t);
        assert_eq!(ui.view(), View::Flash);
        ui.dismiss(t + MS(500));
        ui.tick(&m, t + MS(500));
        assert_eq!(ui.view(), View::Hidden);
        // Unlike one that something else got in front of.
        ui.show_flash(warning.clone(), &m, t + MS(600));
        ui.close(t + MS(700));
        ui.tick(&m, t + MS(700));
        assert_eq!(ui.flash(), Some(&warning));
    }

    #[test]
    fn volume_steps_land_on_multiples_and_stay_in_range() {
        let step = |from, by| (audio(from).stepped(by) * 100.0).round() as i32;
        assert_eq!((step(0.63, 5), step(0.63, -5)), (65, 60));
        assert_eq!((step(0.60, 5), step(0.60, -5)), (65, 55));
        assert_eq!((step(0.63, 1), step(0.63, -1)), (64, 62));
        assert_eq!((step(0.98, 5), step(1.0, 5)), (100, 100));
        assert_eq!((step(0.03, -5), step(0.0, -5)), (0, 0));
        // Set higher by something else: not raised, but not cut either.
        assert_eq!((step(1.2, 5), step(1.2, -5)), (120, 115));
    }

    #[test]
    fn late_echoes_do_not_move_the_volume_back() {
        let t = Instant::now();
        let mut m = model(false);
        m.apply(Event::Audio(Some(audio(0.8))));
        for (i, to) in [0.78, 0.76, 0.74].into_iter().enumerate() {
            m.set_volume(to, t + MS(i as u64 * 20));
        }
        m.instant = t + MS(60);
        // The server still reports the first of them.
        assert_eq!(m.apply(Event::Audio(Some(audio(0.78)))), None);
        assert_eq!(m.audio.as_ref().unwrap().percent(), 74);
        assert_eq!(m.apply(Event::Audio(Some(audio(0.74)))), None);
        // Later on, someone else changes it.
        m.instant = t + MS(3000);
        m.settle_volume(t + MS(3000));
        assert_eq!(m.apply(Event::Audio(Some(audio(0.3)))), Some(Flash::Volume));
        assert_eq!(m.audio.as_ref().unwrap().percent(), 30);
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
        // Another output has its own volume, which is not a change of volume.
        let other = Audio { sink: "t".into(), ..audio(0.9) };
        assert_eq!(m.apply(Event::Audio(Some(other))), Some(Flash::Output));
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
            id: String::new(),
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
