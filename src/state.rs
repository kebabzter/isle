//! Everything the island knows (`Model`) and what it is showing (`Ui`).
//! Neither touches Wayland or the clock directly, so both can be tested.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use jiff::{
    ToSpan,
    civil::{Date, DateTime},
};

use crate::{
    agenda::Agenda,
    config::{Config, Problem},
    habits::Habits,
    ical::Appointment,
    launch::{Entry, Launcher, Mode},
    notes::{self, Note},
    render::scene::Border,
    tabs::{Line, Trouble},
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
    /// The same for the light of the screen.
    LightSlider,
    LightStep(i32),
    ToggleMute,
    Mute(bool),
    CycleSink(i32),
    ToggleMic,
    ToggleDnd,
    /// Connect to this Bluetooth device, or let go of it.
    ToggleDevice(usize),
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
    /// Pause or continue the timer, or start the one that was chosen.
    ToggleTimer,
    /// Start one of this many minutes.
    StartTimer(u32),
    /// Make it longer or shorter by this many minutes.
    TimerStep(i32),
    /// Back to the start, without running.
    ResetTimer,
    /// Put away one that is over.
    StopTimer,
    /// Put away what is on show.
    Dismiss,
    /// Show what is planned on a day.
    PickDay(Date),
    /// Show all about something planned on that day.
    FocusPlan(usize),
    /// Turn the calendar by this many months.
    TurnMonth(i32),
    /// Start the full tool behind the slide.
    OpenTool,
    Pick(usize),
    SwitchMode(Mode),
    /// Turn the help to this page.
    Help(Help),
    /// Do what a notification is about, or one of the other things it offers.
    OpenNote(u32),
    Offer(u32, usize),
    /// Show what it says in the inbox.
    FocusNote(u32),
    DismissNote(u32),
    ClearNotes,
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
    /// How many links were opened there meanwhile, if it is a browser.
    pub links: usize,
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

/// A paired Bluetooth device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// Its name on the bus.
    pub path: String,
    pub name: String,
    pub battery: Option<u8>,
    pub connected: bool,
    /// On the way to being connected, or the other way.
    pub busy: bool,
}

/// A processor, as far as its readings are known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chip {
    /// From 0 to 1.
    pub busy: Option<f32>,
    /// In degrees Celsius.
    pub heat: Option<i32>,
    /// Switched off to save power.
    pub asleep: bool,
}

/// Kept up to date only while its slide is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub cpu: Chip,
    pub gpu: Option<Chip>,
}

/// What was copied.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(Arc<str>),
    /// Nothing to keep, such as a picture or a password.
    Other,
    /// Empty text, as password managers put there to clean up.
    Blank,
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
        to.max(0) as f32 / 100.0
    }

    pub fn sink_label(&self) -> &str {
        self.sinks.iter().find(|s| s.name == self.sink).map_or(&self.sink, |s| &s.label)
    }
}

/// How much light the screen of a laptop gives, in the steps that it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
    pub level: u32,
    pub max: u32,
}

impl Light {
    /// The usual exponent between light and how bright it looks.
    const CURVE: f64 = 4.0;

    /// How bright it looks, from 0 to 1. Eyes tell dark levels apart better than
    /// bright ones, so half as bright is far less than half the light.
    pub fn seen(self) -> f32 {
        self.look() as f32
    }

    fn look(self) -> f64 {
        (self.level as f64 / self.max.max(1) as f64).min(1.0).powf(1.0 / Self::CURVE)
    }

    /// The level that looks this bright.
    pub fn at(self, seen: f64) -> Light {
        let wanted = seen.clamp(0.0, 1.0).powf(Self::CURVE) * self.max as f64;
        self.to(wanted.round() as u32)
    }

    /// The level that looks this many percent brighter or darker.
    pub fn stepped(self, by: i32) -> Light {
        let wanted = self.at(self.look() + by as f64 / 100.0).level;
        // Near the dark end a small step is less than one level.
        let one = self.level.saturating_add_signed(by.signum());
        self.to(if by > 0 { wanted.max(one) } else { wanted.min(one) })
    }

    fn to(self, level: u32) -> Light {
        // Never all the way to black.
        let darkest = (self.max as f64 * 0.02).ceil() as u32;
        Light { level: level.clamp(darkest.min(self.level), self.max), ..self }
    }
}

/// As loud as PulseAudio lets any volume control go: +11 dB, or 153%.
pub const LOUDEST: f32 = 1.5252;

/// What to say on the second push against the wall, and once it breaks.
const REMARKS: [(&str, &str); 6] = [
    ("that was all of it", "fine."),
    ("think of your ears", "they had a good run"),
    ("the neighbours sleep", "not any more"),
    ("100% means all of it", "apparently not"),
    ("this voids the warranty", "worth it"),
    ("there is a wall here", "there was a wall here"),
];

/// What came of turning the volume up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    /// Nothing was in the way.
    Free,
    /// Something was, and it held.
    Hit,
    Broke,
}

/// Louder than 100% distorts, so there is a wall. It gives way to whoever
/// insists, and heals once the volume is below it again.
#[derive(Debug, Default)]
pub struct Wall {
    hits: u8,
    broken: bool,
    /// When the volume was last turned up.
    pushed: Option<Instant>,
    said: Option<(&'static str, Instant)>,
    /// How often it broke, as it does not say the same again.
    times: usize,
}

impl Wall {
    /// Pushes it takes to get through.
    const HOLDS: u8 = 3;
    /// A key that is held down repeats faster than this. That does not count,
    /// so that nobody gets through by accident.
    const APART: Duration = Duration::from_millis(150);
    /// Pushes and remarks are forgotten after this long.
    const MEMORY: Duration = Duration::from_millis(2200);

    /// Pushes it has taken so far.
    pub fn hits(&self) -> u8 {
        self.hits
    }

    pub fn remark(&self) -> Option<&'static str> {
        self.said.map(|(text, _)| text)
    }

    fn say(&mut self, text: &'static str, now: Instant) {
        self.said = Some((text, now + Self::MEMORY));
    }

    /// Turn the volume from `at` up to `to`, or as far as this lets it.
    fn push(&mut self, at: f32, to: f32, now: Instant) -> (f32, Push) {
        let apart = self.pushed.replace(now).is_none_or(|last| now >= last + Self::APART);
        // Something else may have set it higher, and is not yanked down.
        if self.broken || at > 1.005 {
            let most = LOUDEST.max(at);
            return match to >= LOUDEST {
                false => (to, Push::Free),
                true if at < LOUDEST - 0.001 => (most, Push::Free),
                true => (most, if apart { Push::Hit } else { Push::Free }),
            };
        }
        if at < 0.995 {
            return (to.min(1.0), Push::Free);
        }
        if !apart {
            return (at, Push::Free);
        }
        self.hits += 1;
        let (warning, answer) = REMARKS[self.times % REMARKS.len()];
        if self.hits < Self::HOLDS {
            // Once can happen to anyone.
            if self.hits > 1 {
                self.say(warning, now);
            }
            return (at, Push::Hit);
        }
        self.say(answer, now);
        (self.hits, self.broken) = (0, true);
        self.times += 1;
        (to, Push::Broke)
    }

    fn settle(&mut self, now: Instant) {
        self.said.take_if(|(_, until)| now >= *until);
        if self.mended().is_some_and(|at| now >= at) {
            self.hits = 0;
        }
    }

    /// When it has forgotten the pushes, if there were any.
    fn mended(&self) -> Option<Instant> {
        self.pushed.filter(|_| self.hits > 0).map(|at| at + Self::MEMORY)
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.said.map(|(_, until)| until).into_iter().chain(self.mended()).min()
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

/// A key that Hyprland has for a command of isle.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    pub command: String,
    /// The modifiers, as Hyprland counts them.
    pub mods: u32,
    /// The name of the key, as the settings have it.
    pub name: String,
    /// The tab of the user that it opens.
    pub tab: Option<&'static str>,
}

impl Shortcut {
    const SUPER: u32 = 64;

    pub fn has_super(&self) -> bool {
        self.held() & Self::SUPER != 0
    }

    /// All modifiers, also one that is the key itself.
    fn held(&self) -> u32 {
        let itself = match self.name.to_lowercase().as_str() {
            "super_l" | "super_r" => Self::SUPER,
            "control_l" | "control_r" => 4,
            "alt_l" | "alt_r" => 8,
            _ => 0,
        };
        self.mods | itself
    }

    /// The modifiers in words, without the main one if that goes without saying.
    pub fn mods(&self, bare: bool) -> String {
        let all = [(Self::SUPER, "super"), (4, "ctrl"), (8, "alt"), (1, "shift")];
        let held = all.iter().filter(|(bit, _)| self.held() & bit != 0);
        let told = held.filter(|(bit, _)| !(bare && *bit == Self::SUPER));
        told.map(|(_, name)| *name).collect::<Vec<_>>().join(" ")
    }

    pub fn key(&self) -> String {
        let name = self.name.to_lowercase();
        match name.as_str() {
            // The main key all by itself.
            "super_l" | "super_r" | "control_l" | "control_r" | "alt_l" | "alt_r" => "hold",
            "return" => "enter",
            "escape" => "esc",
            "slash" => "/",
            "backslash" => "\\",
            "period" => ".",
            "comma" => ",",
            "semicolon" => ";",
            "apostrophe" => "'",
            "minus" => "-",
            "equal" => "=",
            "grave" => "`",
            "bracketleft" => "[",
            "bracketright" => "]",
            _ => return name,
        }
        .into()
    }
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
/// The longest one to start, in minutes.
const LONGEST: u32 = 24 * 60 - 1;

/// Minutes from what someone typed: `25`, or `1:30` for an hour and a half.
pub fn minutes(typed: &str) -> Option<u32> {
    let number = |s: &str| if s.is_empty() { Some(0) } else { s.parse::<u32>().ok() };
    let all = match typed.split_once(':') {
        Some((hours, minutes)) => number(hours)?.checked_mul(60)?.checked_add(number(minutes)?)?,
        None => number(typed)?,
    };
    (all > 0).then_some(all.min(LONGEST))
}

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
    /// Its name in the settings.
    pub app: String,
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
    /// The first thing that anyone sees of isle.
    Welcome,
    /// Something could not be started.
    Failed(String),
    /// A notification, by its id.
    Note {
        id: u32,
        lasts: Duration,
    },
}

impl Flash {
    pub fn lasts(&self) -> Duration {
        Duration::from_millis(match self {
            Flash::Note { lasts, .. } => return *lasts,
            Flash::Volume | Flash::Brightness(_) | Flash::Mic(_) | Flash::Layout => 1300,
            Flash::Output | Flash::Dnd(_) | Flash::Power { .. } | Flash::Net => 1800,
            Flash::Timer => 1800,
            Flash::Track | Flash::Urgent { .. } => 2800,
            Flash::BatteryLow(_) | Flash::Failed(_) => 6000,
            Flash::Welcome => 30_000,
            // Whoever set it may be away. It waits until someone has seen it.
            Flash::TimerDone => 12 * 3_600_000,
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
        matches!(self, Flash::BatteryLow(_) | Flash::TimerDone | Flash::Welcome | Flash::Failed(_))
    }

    /// Whether the others have to wait for this. What stays for long waits for
    /// them instead.
    fn keeps_others_out(&self) -> bool {
        self.is_warning() && !self.stays()
    }

    /// Whether this stays until someone has seen it, and can be clicked away.
    fn stays(&self) -> bool {
        matches!(self, Flash::TimerDone | Flash::Welcome)
    }

    /// Whether a warning that had to wait is still worth showing.
    fn still_true(&self, model: &Model) -> bool {
        match self {
            Flash::BatteryLow(_) => model.battery.as_ref().is_some_and(|b| !b.plugged),
            // Until there is another one.
            Flash::TimerDone => model.timer_left().is_none(),
            _ => true,
        }
    }

    /// Whether a slide of the panel shows this anyway.
    fn on_slide(&self, slide: Slide) -> bool {
        match self {
            Flash::Volume | Flash::Mic(_) | Flash::Output => slide == Slide::Sound,
            Flash::Layout | Flash::Dnd(_) | Flash::Brightness(_) => slide == Slide::System,
            Flash::Net | Flash::Power { .. } => slide == Slide::System,
            Flash::Track => slide == Slide::Music,
            Flash::Timer => slide == Slide::Timer,
            Flash::Note { .. } => slide == Slide::Inbox,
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
    Brightness(Light),
    Net(Option<Net>),
    Dnd(Option<bool>),
    Devices(Vec<Device>),
    /// Connecting to the device with this path worked, or did not.
    DeviceDone(String),
    Clip(Clip),
    Load(Load),
    /// News from the program behind this tab.
    Tab(&'static str, Page),
    /// The settings were saved, with this wrong in them.
    Settings(Box<Config>, Vec<Problem>),
    Timer(Option<Timer>),
    Player(Option<Player>),
    /// A notification came in, or changed.
    Note(Note),
    /// The app took its notification back.
    NoteGone(u32),
    /// Whether notifications come here, or to some other program.
    Inbox(bool),
    Entries(Mode, Vec<Entry>),
    Shortcuts(Vec<Shortcut>),
    /// All that is planned.
    Agenda(Vec<Appointment>),
    /// Something that was asked for did not work.
    Failed(String),
    /// Another minute began.
    Minute,
    /// Someone picks a part of the screen for a screenshot, or is done with that.
    Picking(bool),
    Command(Command),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Launch(Mode),
    Panel(Option<Slide>),
    /// The keys of isle.
    Keys,
    Peek,
    /// The main key went down or up.
    Hold,
    Release,
    /// Another key or button went down while the main key is.
    Combo,
    /// Change the volume by this many percent.
    Volume(i32),
    /// Set it to this many percent.
    VolumeTo(i32),
    ToggleMute,
    ToggleMic,
    /// Start a timer of this many minutes.
    StartTimer(u32),
    ToggleDnd,
    /// Make the screen brighter by this many percent.
    Light(i32),
    /// Make it this bright, in percent.
    LightTo(i32),
    /// Open the notification on screen, or else the inbox.
    Open,
    /// Put away the notification on screen.
    Dismiss,
    /// Put away all notifications.
    Clear,
    /// Try another corner radius until the next start.
    Radius(f32),
    /// Try another outline until the next start.
    Border(Border),
    /// Introduce isle once more.
    Welcome,
    Quit,
}

/// A volume or a light set here. The system confirms it a little later, and may
/// report older values until then.
#[derive(Debug)]
struct Wanted<T> {
    value: T,
    set: Instant,
    heard: Option<T>,
}

/// Trust the system again this long after the last change made here.
const QUIET: Duration = Duration::from_millis(350);
/// Or after this long, if it never got there.
const GIVE_UP: Duration = Duration::from_millis(2000);

impl<T: Copy + Into<f32>> Wanted<T> {
    /// In place of one that was set before.
    fn new(value: T, before: Option<Wanted<T>>, now: Instant) -> Self {
        Wanted { value, set: now, heard: before.and_then(|w| w.heard) }
    }

    fn until(&self) -> Instant {
        let (wanted, heard) = (self.value.into(), self.heard.map(Into::<f32>::into));
        let there = heard.is_some_and(|v| (v - wanted).abs() < 0.006);
        self.set + if there { QUIET } else { GIVE_UP }
    }

    /// Hear a value from the system. Returns the one to show.
    fn hear(&mut self, value: T) -> T {
        self.heard = Some(value);
        self.value
    }
}

impl From<Light> for f32 {
    fn from(light: Light) -> f32 {
        light.seen()
    }
}

#[derive(Debug)]
pub struct Model {
    pub now: DateTime,
    pub habits: Habits,
    pub unix: i64,
    pub instant: Instant,
    pub hypr: Hypr,
    pub shortcuts: Vec<Shortcut>,
    pub audio: Option<Audio>,
    pub battery: Option<Battery>,
    pub brightness: Option<Light>,
    pub net: Option<Net>,
    pub dnd: Option<bool>,
    pub devices: Vec<Device>,
    pub load: Load,
    /// What the tabs of the user show. Nothing for those that only just began.
    pub pages: BTreeMap<&'static str, Page>,
    pub timer: Option<Timer>,
    /// Seconds that the timer has in all, as far as isle knows.
    pub timer_length: i64,
    pub agenda: Agenda,
    pub player: Option<Player>,
    /// Open notifications, the newest last.
    pub notes: Vec<Note>,
    /// Whether they come here. If not, some other program shows them.
    pub inbox: bool,
    /// Drives the equaliser bars.
    pub beat: u32,
    /// Where the progress line is being dragged to.
    pub seeking: Option<Duration>,
    pub wall: Wall,
    /// A volume for the output of this name.
    wanted: Option<(String, Wanted<f32>)>,
    wanted_light: Option<Wanted<Light>>,
    warned: u8,
}

const LOW: [u8; 3] = [15, 10, 5];

impl Model {
    pub fn new(now: DateTime, unix: i64) -> Self {
        Model {
            now,
            habits: Habits::default(),
            unix,
            instant: Instant::now(),
            hypr: Hypr::default(),
            shortcuts: Vec::new(),
            audio: None,
            battery: None,
            brightness: None,
            net: None,
            dnd: None,
            devices: Vec::new(),
            load: Load::default(),
            pages: BTreeMap::new(),
            timer: None,
            timer_length: 0,
            agenda: Agenda::default(),
            player: None,
            notes: Vec::new(),
            inbox: false,
            beat: 0,
            seeking: None,
            wall: Wall::default(),
            wanted: None,
            wanted_light: None,
            warned: 100,
        }
    }

    pub fn timer_left(&self) -> Option<i64> {
        self.timer.as_ref()?.left(self.unix)
    }

    /// The timer changed. Returns what it was.
    pub fn set_timer(&mut self, new: Option<Timer>) -> Option<Timer> {
        let before = self.timer_left();
        let old = std::mem::replace(&mut self.timer, new);
        if let Some(left) = self.timer_left() {
            // Pausing rounds to whole seconds, which makes it no longer.
            let more = left - before.unwrap_or(0);
            self.timer_length = match before {
                None => left,
                Some(_) if more.abs() > 2 => (self.timer_length + more).max(left),
                Some(_) => self.timer_length.max(left),
            };
        }
        old
    }

    /// The length of the timer in minutes, to start it once more.
    pub fn timer_minutes(&self) -> Option<u32> {
        self.timer_left()?;
        Some(((self.timer_length + 59) / 60).clamp(1, LONGEST as i64) as u32)
    }

    /// How much of the timer is over, from 0 to 1.
    pub fn timer_ran(&self) -> f32 {
        let left = self.timer_left().unwrap_or(0) as f32;
        1.0 - (left / self.timer_length.max(1) as f32).clamp(0.0, 1.0)
    }

    /// How far the volume can go towards `to` right now.
    pub fn turn_volume(&mut self, to: f32, now: Instant) -> (f32, Push) {
        let Some(audio) = &self.audio else { return (to, Push::Free) };
        let at = audio.volume;
        if at.min(to) < 0.995 {
            (self.wall.hits, self.wall.broken) = (0, false);
        }
        if to <= at || audio.muted {
            // Without sound, there is no insisting on more of it.
            return (to.clamp(0.0, at.max(1.0)), Push::Free);
        }
        self.wall.push(at, to, now)
    }

    /// Set the volume here at once, before the sound server knows.
    pub fn set_volume(&mut self, to: f32, now: Instant) {
        if let Some(audio) = &mut self.audio {
            audio.volume = to;
            let before = self.wanted.take().map(|(_, w)| w);
            self.wanted = Some((audio.sink.clone(), Wanted::new(to, before, now)));
        }
    }

    /// The same for the light of the screen.
    pub fn set_light(&mut self, to: Light, now: Instant) {
        self.brightness = Some(to);
        self.wanted_light = Some(Wanted::new(to, self.wanted_light.take(), now));
    }

    /// Go back to what the server says once it had time to catch up.
    pub fn settle_volume(&mut self, now: Instant) {
        self.wall.settle(now);
        if let Some((_, wanted)) = self.wanted.take_if(|(_, w)| now >= w.until())
            && let (Some(audio), Some(heard)) = (&mut self.audio, wanted.heard)
        {
            audio.volume = heard;
        }
    }

    pub fn settle_light(&mut self, now: Instant) {
        let over = self.wanted_light.take_if(|w| now >= w.until());
        if let Some(heard) = over.and_then(|w| w.heard) {
            self.brightness = Some(heard);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let volume = self.wanted.as_ref().map(|(_, w)| w.until());
        let light = self.wanted_light.as_ref().map(Wanted::until);
        [volume, light, self.wall.next_deadline()].into_iter().flatten().min()
    }

    /// Keep a volume set here in place of older ones the server still sends.
    fn reconcile(&mut self, mut new: Audio) -> Audio {
        match &mut self.wanted {
            Some((sink, w)) if *sink == new.sink => new.volume = w.hear(new.volume),
            _ => self.wanted = None,
        }
        new
    }

    /// The time it is, as everybody writes it.
    pub fn clock(&self) -> String {
        self.habits.now(self.now)
    }

    pub fn note(&self, id: u32) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// Keep a notification, in place of an older version of it. Returns those
    /// that had to make room.
    pub fn add_note(&mut self, note: Note) -> Vec<u32> {
        self.notes.retain(|n| n.id != note.id);
        self.notes.push(note);
        let over = self.notes.len().saturating_sub(notes::MOST);
        self.notes.drain(..over).map(|n| n.id).collect()
    }

    pub fn remove_note(&mut self, id: u32) -> Option<Note> {
        let at = self.notes.iter().position(|n| n.id == id)?;
        Some(self.notes.remove(at))
    }

    /// Notifications that nobody has looked at yet.
    pub fn unseen(&self) -> usize {
        self.notes.iter().filter(|n| !n.seen).count()
    }

    /// Whether the island shows the same thing itself: the end of the timer
    /// that it runs, or the track that a player it follows went on to.
    pub fn is_told(&self, note: &Note, timer: &str, players: &[String]) -> bool {
        let from = |name: &str| !name.is_empty() && note.app.eq_ignore_ascii_case(name);
        // The script may be a moment ahead of the news about it.
        let over = match self.timer {
            Some(Timer::Running(end)) => end <= self.unix + 2,
            Some(Timer::Done) => true,
            _ => false,
        };
        let track = |p: &Player| {
            !p.title.is_empty() && (note.title.contains(&p.title) || note.body.contains(&p.title))
        };
        (from(timer) && over)
            || self.player.as_ref().is_some_and(|p| {
                let followed = || players.iter().any(|name| from(name));
                track(p) && if players.is_empty() { from(&p.app) } else { followed() }
            })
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
                // Quiet means quiet, and the workspaces still show it. But who
                // opens a link wants to know where it went, each time.
                let quiet = self.dnd == Some(true);
                let wanted = |c: &&Call| !quiet || c.links > 0;
                let same = |o: &Call, c: &Call| (&o.window, o.links) == (&c.window, c.links);
                let known = |c: &Call| old.calls.iter().any(|o| same(o, c));
                let mut fresh = self.hypr.calls.iter().rev().filter(|c| !known(c)).filter(wanted);
                let Call { app, workspace, .. } = fresh.next()?.clone();
                Some(Flash::Urgent { app, workspace, more: fresh.count() })
            }
            Event::Shortcuts(new) => {
                self.shortcuts = new;
                None
            }
            Event::Agenda(all) => {
                self.agenda.set(all);
                None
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
                let new = self.wanted_light.as_mut().map_or(new, |w| w.hear(new));
                let old = self.brightness.replace(new)?;
                (old != new).then_some(Flash::Brightness(new.seen()))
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
            Event::Devices(mut new) => {
                for device in &mut new {
                    let old = self.devices.iter().find(|d| d.path == device.path);
                    device.busy = old.is_some_and(|d| d.busy && d.connected == device.connected);
                }
                self.devices = new;
                None
            }
            Event::DeviceDone(path) => {
                self.devices.iter_mut().filter(|d| d.path == path).for_each(|d| d.busy = false);
                None
            }
            Event::Timer(new) => {
                let old = self.set_timer(new);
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
            Event::Inbox(here) => {
                self.inbox = here;
                None
            }
            Event::Load(load) => {
                self.load = load;
                None
            }
            Event::Tab(name, page) => {
                match page {
                    // What it said before is better than that.
                    Page::Waiting => _ = self.pages.entry(name).or_insert(page),
                    _ => _ = self.pages.insert(name, page),
                }
                None
            }
            // Up to the shell, which has to answer some of them.
            Event::Note(_) | Event::NoteGone(_) | Event::Clip(_) | Event::Settings(..) => None,
            Event::Entries(..)
            | Event::Command(_)
            | Event::Failed(_)
            | Event::Minute
            | Event::Picking(_) => None,
        }
    }
}

/// What there is on a tab of the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// Its program takes a moment.
    Waiting,
    Lines(Vec<Line>),
    Failed(Trouble),
}

/// The panel shows one of these at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Music,
    Sound,
    Time,
    Timer,
    System,
    Load,
    Inbox,
    /// What a program of the user prints.
    Own(&'static str),
}

impl Slide {
    /// The built-in ones, in the order they have unless the settings say other.
    pub const ALL: [Slide; 7] = [
        Slide::Music,
        Slide::Sound,
        Slide::Time,
        Slide::Timer,
        Slide::System,
        Slide::Load,
        Slide::Inbox,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Slide::Music => "music",
            Slide::Sound => "sound",
            Slide::Time => "time",
            Slide::Timer => "timer",
            Slide::System => "system",
            Slide::Load => "load",
            Slide::Inbox => "inbox",
            Slide::Own(name) => name,
        }
    }

    pub fn parse(name: &str) -> Option<Slide> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Whether there is something to show. Without a player or notifications,
    /// their slides only appear when asked for.
    pub fn is_available(self, model: &Model) -> bool {
        match self {
            Slide::Music => model.player.is_some(),
            Slide::Sound => model.audio.is_some(),
            Slide::Time | Slide::Timer | Slide::System | Slide::Load | Slide::Own(_) => true,
            Slide::Inbox => !model.notes.is_empty(),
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
            // What is planned depends on the day: see `Ui::items`.
            Slide::Time => vec![vec![PanelItem::Calendar]],
            Slide::Timer => vec![vec![PanelItem::Timer]],
            Slide::System => {
                let light = model.brightness.map(|_| PanelItem::Light);
                let layout = (model.hypr.layouts.len() > 1).then_some(PanelItem::Layout);
                let dnd = model.dnd.map(|_| PanelItem::Dnd);
                let mut rows: Vec<Vec<PanelItem>> = vec![
                    light.into_iter().collect(),
                    [layout, dnd].into_iter().flatten().collect(),
                ];
                rows.extend((0..model.devices.len()).map(|at| vec![PanelItem::Device(at)]));
                rows
            }
            // Only to look at.
            Slide::Load | Slide::Own(_) => vec![],
            Slide::Inbox => {
                let row = |note: &Note| {
                    let actions =
                        (0..note.actions.len()).map(|i| PanelItem::NoteAction(note.id, i));
                    std::iter::once(PanelItem::Note(note.id)).chain(actions).collect()
                };
                model.notes.iter().rev().map(row).collect()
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
    /// Something planned, by its place on that day.
    Plan(usize),
    Light,
    Layout,
    Dnd,
    /// A Bluetooth device, by its place in the list.
    Device(usize),
    /// A notification by its id, and one of the things it offers.
    Note(u32),
    NoteAction(u32, usize),
}

impl PanelItem {
    /// The notification this is about.
    pub fn note(self) -> Option<u32> {
        match self {
            PanelItem::Note(id) | PanelItem::NoteAction(id, _) => Some(id),
            _ => None,
        }
    }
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
    Help,
}

/// A page of the help: keys that work anywhere, or only there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Help {
    Anywhere,
    Panel,
    Launcher,
}

impl Help {
    pub const ALL: [Help; 3] = [Help::Anywhere, Help::Panel, Help::Launcher];
}

/// Who has not pressed a key for this long may not know which ones there are.
const HESITATION: Duration = Duration::from_secs(1);
const DWELL: Duration = Duration::from_millis(120);
/// For this long after closing, a resting pointer does not open the bar.
const REARM: Duration = Duration::from_secs(1);
const GRACE: Duration = Duration::from_millis(350);
const PEEK: Duration = Duration::from_millis(3000);
/// Long enough that ordinary shortcuts do not make the island appear.
const HOLD: Duration = Duration::from_millis(220);
const LINGER: Duration = Duration::from_millis(500);
/// The workspaces stay at least this long after going to another one.
const ARRIVAL: Duration = Duration::from_millis(1200);
/// A notification stays this long after the pointer left it.
const READ: Duration = Duration::from_millis(1500);
/// Notifications listed at a time.
pub const INBOX: usize = 5;
/// In case the release never arrives, as when the screen locks. Then the main
/// key counts as up again after this long.
const HOLD_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Ui {
    /// Name of the monitor the island is on.
    pub monitor: String,
    pub launcher: Launcher,
    /// The slides to page through, in this order.
    pub tabs: Vec<Slide>,
    /// The last slide shown.
    slide: Slide,
    item: Option<PanelItem>,
    /// Months the calendar is away from today.
    months: i32,
    /// The day that was picked on it.
    day: Option<Date>,
    /// Minutes that the next timer will run.
    pub minutes: u32,
    /// Lengths to choose from, the shortest first.
    pub presets: Vec<u32>,
    /// What was typed on the slide of the timer, in place of the minutes.
    typed: String,
    page: View,
    flash: Option<(Flash, Instant)>,
    /// Warnings that wait until they can be seen.
    waiting: Vec<Flash>,
    /// Notifications that wait until they can be seen, the newest last.
    later: Vec<u32>,
    /// Those that a newer one on screen has covered, and when their time is over.
    covered: Vec<(u32, Instant)>,
    /// The one whose place the workspaces took.
    aside: Option<u32>,
    /// Those that were on screen for their time.
    shown: Vec<u32>,
    /// The first notification listed in the inbox.
    top: usize,
    help: Help,
    /// What the help covers, to go back to.
    behind: Option<View>,
    /// News shown in the frame of the panel or the launcher.
    echo: Option<(Flash, Instant)>,
    /// The bar shows the volume gauge until then.
    adjusting: Option<Instant>,
    /// The pointer moved onto the workspaces or a notification, which stay for
    /// as long.
    pinned: bool,
    /// When the island was last put away on purpose.
    closed: Option<Instant>,
    /// The pointer rests on the screen edge since then.
    edge: Option<(String, Instant)>,
    /// Hide the bar at this time, unless the pointer returns.
    hide_at: Option<Instant>,
    held: Option<Instant>,
    /// Show the workspaces at this time, if the key is still held.
    workspaces_at: Option<Instant>,
    /// They stay until then, even if the key is let go.
    arrived: Option<Instant>,
    /// Every monitor shows its own, as the key was held for that.
    everywhere: bool,
    /// Workspaces are visible until then.
    workspaces: Option<Instant>,
    /// Close what was opened after this long without anyone using it.
    pub patience: Option<Duration>,
    /// When someone last did something with the island.
    touched: Option<Instant>,
    /// What is open, since when, and whether it tells its keys by now.
    place: (View, Slide),
    came: Option<Instant>,
    pub hinted: bool,
}

impl Ui {
    pub fn new(launcher: Launcher) -> Self {
        Ui {
            monitor: String::new(),
            launcher,
            tabs: Slide::ALL.into(),
            slide: Slide::Time,
            item: None,
            months: 0,
            day: None,
            minutes: 60,
            presets: Vec::new(),
            typed: String::new(),
            page: View::Hidden,
            flash: None,
            waiting: Vec::new(),
            later: Vec::new(),
            covered: Vec::new(),
            aside: None,
            shown: Vec::new(),
            top: 0,
            help: Help::Anywhere,
            behind: None,
            echo: None,
            adjusting: None,
            pinned: false,
            closed: None,
            edge: None,
            hide_at: None,
            held: None,
            workspaces_at: None,
            arrived: None,
            everywhere: false,
            workspaces: None,
            patience: None,
            touched: None,
            place: (View::Hidden, Slide::Time),
            came: None,
            hinted: false,
        }
    }

    pub fn view(&self) -> View {
        match (self.page, &self.flash) {
            (View::Panel | View::Launcher | View::Help, _) => self.page,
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
        matches!(self.page, View::Panel | View::Launcher | View::Help)
    }

    /// Someone uses the island right now.
    pub fn touch(&mut self, now: Instant) {
        self.touched = Some(now);
    }

    /// When to tell the keys of what is open.
    fn hint_at(&self) -> Option<Instant> {
        let waits = matches!(self.page, View::Panel | View::Launcher) && !self.hinted;
        self.came.max(self.touched).filter(|_| waits).map(|at| at + HESITATION)
    }

    /// When nobody will have used what is open for too long.
    fn idle_at(&self) -> Option<Instant> {
        (self.page != View::Hidden).then(|| Some(self.touched? + self.patience?)).flatten()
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

    /// Someone clicked on the time that the line of this monitor shows.
    pub fn open_time(&mut self, monitor: &str) {
        self.monitor = monitor.to_owned();
        self.show_slide(Slide::Time);
    }

    pub fn island_enter(&mut self) {
        self.hide_at = None;
    }

    /// The pointer moved on the island. Merely appearing below a resting
    /// pointer does not count.
    pub fn island_hover(&mut self) {
        self.pinned = self.view() == View::Workspaces || self.note().is_some();
    }

    pub fn island_leave(&mut self, now: Instant) {
        if self.page == View::Bar {
            self.hide_at = Some(now + GRACE);
        }
        if !std::mem::take(&mut self.pinned) {
            return;
        }
        if let Some(until) = &mut self.workspaces {
            *until = now + GRACE;
        }
        if let Some((Flash::Note { .. }, until)) = &mut self.flash {
            *until = (*until).max(now + READ);
        }
    }

    /// Whether the pointer goes through to the windows below. A notice must
    /// not catch a click that was meant for a browser tab. Notifications do,
    /// as there is something to click.
    pub fn is_ghost(&self) -> bool {
        let clicks = self.note().is_some() || self.flash().is_some_and(Flash::stays);
        self.view() == View::Flash && self.page == View::Hidden && !clicks
    }

    // ---- Notifications ----

    /// The notification on screen.
    pub fn note(&self) -> Option<u32> {
        match self.flash() {
            Some(Flash::Note { id, .. }) if self.view() == View::Flash => Some(*id),
            _ => None,
        }
    }

    /// Whether the pointer rests on the notification, so it shows all it has.
    pub fn is_reading(&self) -> bool {
        self.pinned && self.note().is_some()
    }

    /// How many others there are below the one on screen, or waiting for it.
    pub fn covered(&self) -> usize {
        self.covered.len() + self.later.len()
    }

    /// The notification that keys act on: the one on screen, or the one that was
    /// until the main key of the shortcut brought up the workspaces.
    pub fn target_note(&self) -> Option<u32> {
        let aside = self.aside.filter(|id| self.workspaces.is_some() && self.later.contains(id));
        self.note().or(aside)
    }

    /// Show a notification, or let it wait until it can be seen.
    pub fn show_note(&mut self, id: u32, model: &Model, now: Instant) {
        let Some(note) = model.note(id) else { return };
        let flash = Flash::Note { id, lasts: note.lasts() };
        self.later.retain(|n| *n != id);
        self.covered.retain(|(n, _)| *n != id);
        if self.is_modal() {
            if self.page == View::Panel && self.slide != Slide::Inbox {
                self.echo = Some((flash, now + Flash::Track.lasts()));
            }
            return self.later.push(id);
        }
        let warned = self.flash().is_some_and(Flash::keeps_others_out);
        let Some(monitor) = model.hypr.focused().filter(|_| !warned && self.workspaces.is_none())
        else {
            return self.later.push(id);
        };
        let on = self.note();
        if let Some(other) = on.filter(|on| *on != id)
            && let Some((Flash::Note { lasts, .. }, until)) = self.flash
        {
            let below = model.note(other);
            // Whoever is reading, or has to act, comes first.
            if self.pinned || (below.is_some_and(Note::is_critical) && !note.is_critical()) {
                return self.later.push(id);
            }
            // One that came at the same moment was not seen at all. The inbox
            // has it, unless it is not to be kept.
            if until == now + lasts && below.is_some_and(|n| n.transient) {
                self.later.push(other);
            } else {
                self.covered.push((other, until));
            }
        }
        if self.page == View::Hidden && on.is_none() {
            self.monitor = monitor.name.clone();
        }
        if self.flash().is_some_and(Flash::stays) {
            // It comes back after this.
            self.drop_flash();
        }
        // The pointer has not moved onto a new one yet.
        self.pinned &= on == Some(id);
        let until = now + flash.lasts();
        self.flash = Some((flash, until));
    }

    /// With nothing on screen, go on with the notifications that wait, or that
    /// still have some time left.
    fn next_note(&mut self, model: &Model, now: Instant) {
        if model.dnd == Some(true) {
            let quiet = |id: u32| !model.note(id).is_some_and(Note::is_critical);
            self.shown.extend(self.later.extract_if(.., |id| quiet(*id)));
            self.shown.extend(self.covered.extract_if(.., |(id, _)| quiet(*id)).map(|c| c.0));
        }
        if !self.later.is_empty() {
            // The last one ends up on top, unless another is urgent.
            for id in std::mem::take(&mut self.later) {
                self.show_note(id, model, now);
            }
        } else if let Some((id, until)) = self.covered.pop() {
            self.show_note(id, model, now);
            if let Some((Flash::Note { .. }, end)) = &mut self.flash {
                *end = until;
            }
        }
    }

    /// A notification is no longer there. The one below it gets its turn.
    pub fn forget_note(&mut self, id: u32, model: &Model, now: Instant) {
        let target = self.target_note() == Some(id);
        self.later.retain(|n| *n != id);
        self.covered.retain(|(n, _)| *n != id);
        self.shown.retain(|n| *n != id);
        if !target {
            return;
        }
        // Someone is working through them, so the next one starts over.
        if let Some((next, _)) = self.covered.pop() {
            self.later.push(next);
        }
        self.aside = self.later.last().copied();
        if matches!(self.flash, Some((Flash::Note { .. }, _))) {
            self.flash = None;
            self.pinned = false;
            self.closed = Some(now);
        }
        if self.view() == View::Hidden {
            self.next_note(model, now);
        }
    }

    /// Those that were on screen for their time since the last call.
    pub fn take_shown(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.shown)
    }

    /// The notifications listed in the inbox, counted from the newest.
    pub fn inbox_page(&self, model: &Model) -> std::ops::Range<usize> {
        let len = model.notes.len();
        let top = self.top.min(len.saturating_sub(INBOX));
        top..len.min(top + INBOX)
    }

    /// Keep the focus of the inbox on one notification, and that one in view.
    fn follow_inbox(&mut self, model: &Model) {
        let focus = self.item(model);
        self.item = focus;
        let at = |id| model.notes.iter().rev().position(|n| n.id == id);
        if let Some(at) = focus.and_then(PanelItem::note).and_then(at) {
            self.top = self.top.clamp((at + 1).saturating_sub(INBOX), at);
        }
    }

    /// Focus what is next to a notification that is about to go.
    pub fn step_off(&mut self, id: u32, model: &Model) {
        if self.item.and_then(PanelItem::note) != Some(id) {
            return;
        }
        let rows: Vec<u32> = model.notes.iter().rev().map(|n| n.id).collect();
        let at = rows.iter().position(|n| *n == id).unwrap_or(0);
        let next = rows.get(at + 1).or(at.checked_sub(1).and_then(|at| rows.get(at)));
        self.item = next.map(|id| PanelItem::Note(*id));
    }

    // ---- Notices ----

    /// Show a warning as soon as there is a monitor to show it on.
    pub fn warn(&mut self, warning: Flash) {
        // A newer one of the same kind replaces the old one.
        let kind = std::mem::discriminant(&warning);
        self.waiting.retain(|w| std::mem::discriminant(w) != kind);
        self.waiting.push(warning);
    }

    /// Put away the notice. A warning or a notification gets another chance.
    fn drop_flash(&mut self) {
        match self.flash.take() {
            Some((Flash::Note { id, .. }, _)) => {
                self.later.push(id);
                self.pinned = false;
            }
            Some((flash, _)) if flash.is_warning() => self.waiting.insert(0, flash),
            _ => {}
        }
    }

    pub fn show_flash(&mut self, flash: Flash, model: &Model, now: Instant) {
        // One warning at a time, and none behind something else.
        let shown = self.flash().is_some_and(Flash::keeps_others_out);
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
        if let Some(id) = self.note().filter(|_| !flash.is_answer() && !flash.is_warning()) {
            // Nobody asked for this, and someone may be reading. A critical one
            // can be there for hours, and comes back.
            if self.pinned || !model.note(id).is_some_and(Note::is_critical) {
                return;
            }
        }
        if self.page == View::Bar && self.note().is_none() && flash.on_bar() {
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

    /// What went wrong is right again, or something else is wrong now.
    pub fn take_back_failure(&mut self) {
        let failed = |f: &Flash| matches!(f, Flash::Failed(_));
        self.waiting.retain(|w| !failed(w));
        self.flash.take_if(|(f, _)| failed(f));
    }

    /// Someone has seen that the time is up. Returns whether it was.
    pub fn end_alarm(&mut self, now: Instant) -> bool {
        let waited = self.waiting.len();
        self.waiting.retain(|w| *w != Flash::TimerDone);
        let shown = self.flash.take_if(|(f, _)| *f == Flash::TimerDone).is_some();
        if shown {
            // It may go away below a pointer at the edge.
            self.closed = Some(now);
        }
        shown || self.waiting.len() < waited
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

    /// The slide with the same gauges as what is on show.
    pub fn gauges(&self) -> Slide {
        match (self.view(), self.flash()) {
            (View::Panel, _) => self.slide,
            (View::Flash, Some(Flash::Brightness(_))) => Slide::System,
            _ => Slide::Sound,
        }
    }

    /// Whether the bar shows the volume in full.
    pub fn adjusting(&self) -> bool {
        self.adjusting.is_some()
    }

    // ---- Commands ----

    pub fn command(&mut self, command: Command, model: &Model, now: Instant) {
        let monitor = model.hypr.focused().map(|m| m.name.clone()).unwrap_or_default();
        self.touch(now);
        match command {
            Command::Launch(mode) => {
                if self.page == View::Launcher && self.launcher.mode() == mode {
                    return self.close(now);
                }
                self.open(View::Launcher, monitor);
                self.launcher.open(mode);
            }
            Command::Panel(slide) => {
                let slide = slide.unwrap_or_else(|| match self.page {
                    View::Panel => self.slide,
                    _ => self.home(model),
                });
                if self.page == View::Panel && self.slide == slide {
                    return self.close(now);
                }
                if slide == Slide::Timer {
                    self.end_alarm(now);
                }
                if self.page != View::Panel {
                    self.open(View::Panel, monitor);
                }
                self.show_slide(slide);
            }
            Command::Keys => {
                if self.page == View::Help {
                    return match self.behind.take() {
                        Some(page) => (self.page, self.echo) = (page, None),
                        None => self.close(now),
                    };
                }
                self.behind = self.is_modal().then_some(self.page);
                self.help = match self.behind {
                    Some(View::Panel) => Help::Panel,
                    Some(View::Launcher) => Help::Launcher,
                    _ => Help::Anywhere,
                };
                match self.behind {
                    // Everything there stays as it is.
                    Some(_) => (self.page, self.echo) = (View::Help, None),
                    None => self.open(View::Help, monitor),
                }
            }
            // With one on screen, the shell opens that.
            Command::Open => self.command(Command::Panel(Some(Slide::Inbox)), model, now),
            Command::Peek => {
                if self.page == View::Bar {
                    return self.dismiss(now);
                }
                self.open(View::Bar, monitor);
                self.hide_at = Some(now + PEEK);
            }
            Command::Hold => {
                self.held = Some(now + HOLD_LIMIT);
                if self.workspaces.is_some() {
                    // Still there from last time, so just stay.
                    self.workspaces = Some(now + HOLD_LIMIT);
                }
                self.workspaces_at = Some(now + HOLD).filter(|_| !self.is_everywhere());
            }
            Command::Release => {
                self.held = None;
                self.workspaces_at = None;
                if self.workspaces.is_some() {
                    self.workspaces = Some(self.linger(now));
                }
            }
            // This is a shortcut and no wish to see the workspaces. If it goes
            // to another one, they show up all the same.
            Command::Combo => {
                self.held = Some(now + HOLD_LIMIT);
                self.workspaces_at = None;
                self.arrived = None;
                if self.workspaces.is_some() {
                    self.workspaces = Some(now + LINGER);
                }
            }
            // Up to the shell.
            _ => {}
        }
    }

    fn linger(&self, now: Instant) -> Instant {
        (now + LINGER).max(self.arrived.unwrap_or(now))
    }

    /// The focus went to another workspace, or only to one that was on screen
    /// already, on another monitor.
    pub fn workspace_changed(&mut self, model: &Model, switched: bool, now: Instant) {
        // Typing now is meant for the windows there.
        if self.is_modal() {
            self.close(now);
        }
        if switched {
            self.arrived = Some(now + ARRIVAL);
        }
        let covered = model.hypr.focused().is_some_and(|m| m.fullscreen);
        if self.is_held(now) || self.workspaces.is_some() || (switched && !covered) {
            self.show_workspaces(model, now);
        }
    }

    /// Whether the other monitors show their workspaces as well.
    pub fn is_everywhere(&self) -> bool {
        self.everywhere && self.view() == View::Workspaces
    }

    fn show_workspaces(&mut self, model: &Model, now: Instant) {
        self.workspaces_at = None;
        self.everywhere &= self.workspaces.is_some();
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
        self.aside = self.note();
        self.drop_flash();
        let held = self.is_held(now);
        self.workspaces = Some(if held { now + HOLD_LIMIT } else { self.linger(now) });
        self.held = self.workspaces.filter(|_| held);
    }

    fn is_held(&self, now: Instant) -> bool {
        self.held.is_some_and(|until| now < until)
    }

    fn open(&mut self, page: View, monitor: String) {
        // Growing out of a visible island keeps it where it is.
        if self.view() == View::Hidden || page != View::Panel {
            self.monitor = monitor;
        }
        self.clear();
        // Who opens something knows how to.
        self.waiting.retain(|w| *w != Flash::Welcome);
        self.page = page;
        self.edge = None;
        self.item = None;
        self.typed.clear();
        self.turn_month(0);
    }

    pub fn close(&mut self, now: Instant) {
        self.clear();
        self.page = View::Hidden;
        self.closed = Some(now);
    }

    /// Close because someone asked for it. A warning on show has been seen then.
    pub fn dismiss(&mut self, now: Instant) {
        if self.note().is_none() {
            self.flash = None;
        }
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

    // ---- Help ----

    pub fn help(&self) -> Help {
        self.help
    }

    pub fn show_help(&mut self, page: Help) {
        self.help = page;
    }

    /// Go some pages forwards or backwards, around the end.
    pub fn turn_help(&mut self, by: i32) {
        let pages = Help::ALL.len() as i32;
        self.help = Help::ALL[(self.help as i32 + by).rem_euclid(pages) as usize];
    }

    // ---- Panel ----

    pub fn slide(&self) -> Slide {
        self.slide
    }

    /// The slides to page through, and the current one in any case.
    pub fn slides(&self, model: &Model) -> Vec<Slide> {
        let listed = |s: &&Slide| **s == self.slide || s.is_available(model);
        let mut slides: Vec<Slide> = self.tabs.iter().filter(listed).copied().collect();
        if !slides.contains(&self.slide) {
            slides.push(self.slide);
        }
        slides
    }

    /// Where the panel opens: at the last slide, unless there is nothing on it,
    /// or it was only there because someone asked for it.
    fn home(&self, model: &Model) -> Slide {
        let fits = |s: &Slide| self.tabs.contains(s) && s.is_available(model);
        let first = || self.tabs.iter().copied().find(|s| s.is_available(model));
        let usual = [self.slide, Slide::Time].into_iter().find(fits).or_else(first);
        usual.or(self.tabs.first().copied()).unwrap_or(Slide::Time)
    }

    /// Whether a slide comes after another one.
    pub fn is_after(&self, slide: Slide, other: Slide) -> bool {
        let place = |s| self.tabs.iter().position(|t| *t == s).unwrap_or(self.tabs.len());
        place(slide) > place(other)
    }

    /// Open the panel at a slide, or go there.
    pub fn show_slide(&mut self, slide: Slide) {
        if self.page != View::Panel {
            self.open(View::Panel, self.monitor.clone());
        }
        self.slide = slide;
        self.item = None;
        self.typed.clear();
        self.turn_month(0);
        self.echo = None;
        self.top = 0;
    }

    /// Go some slides forwards or backwards, around the end.
    pub fn turn(&mut self, by: i32, model: &Model) {
        let slides = self.slides(model);
        let at = slides.iter().position(|s| *s == self.slide).unwrap_or(0);
        self.show_slide(slides[(at as i32 + by).rem_euclid(slides.len() as i32) as usize]);
    }

    fn items(&self, model: &Model) -> Vec<Vec<PanelItem>> {
        let mut items = self.slide.items(model);
        if self.slide == Slide::Time && !model.agenda.is_empty() {
            // On a day with nothing planned, the focus can still go on to others.
            let plans = model.agenda.on(self.day(model)).len().max(1);
            items.extend((0..plans).map(|at| vec![PanelItem::Plan(at)]));
        }
        items
    }

    /// The focused item of the slide.
    pub fn item(&self, model: &Model) -> Option<PanelItem> {
        let items = self.items(model);
        let mut all = items.iter().flatten().copied();
        // The light has keys that work right away, and what is below it does not.
        let first = all.clone().find(|i| *i != PanelItem::Light).or(all.clone().next());
        self.item.filter(|item| all.any(|i| i == *item)).or(first)
    }

    pub fn focus(&mut self, item: PanelItem) {
        self.item = Some(item);
    }

    /// The list of devices changed. The focus stays on the same one, if it is
    /// still there.
    pub fn follow_device(&mut self, before: &[String], after: &[String]) {
        if let Some(PanelItem::Device(at)) = self.item {
            let there = after.iter().position(|path| Some(path) == before.get(at));
            self.item = there.map(PanelItem::Device);
        }
    }

    /// Move the focus on a slide, stopping at the ends. On a slide with only
    /// one row, up and down also go left and right.
    pub fn step_item(&mut self, across: i32, down: i32, model: &Model) {
        let items = self.items(model);
        let Some(item) = self.item(model) else { return };
        let row = items.iter().position(|r| r.contains(&item)).unwrap_or(0);
        let col = items[row].iter().position(|i| *i == item).unwrap_or(0);
        let step =
            |at: usize, by: i32, len: usize| at.saturating_add_signed(by as isize).min(len - 1);
        let next = if down != 0 && items.len() > 1 {
            let next = &items[step(row, down, items.len())];
            // What a notification offers is only listed once it has the focus.
            if item.note().is_some() { next[0] } else { next[col.min(next.len() - 1)] }
        } else {
            items[row][step(col, across + down, items[row].len())]
        };
        self.item = match next {
            // What is over by now comes before that.
            PanelItem::Plan(0) if down > 0 => Some(self.first_plan(model)),
            next => Some(next),
        };
    }

    /// The first day of the month the calendar shows.
    pub fn month(&self, model: &Model) -> Date {
        let first = model.now.date().first_of_month();
        first.saturating_add(self.months.months())
    }

    /// Turn the calendar by some months, or back to today with 0.
    pub fn turn_month(&mut self, by: i32) {
        self.months = if by == 0 { 0 } else { self.months + by };
        self.day = None;
    }

    /// The day whose plans are listed: the one that was picked, or else the next
    /// one in this month that has any.
    pub fn day(&self, model: &Model) -> Date {
        let (today, month) = (model.now.date(), self.month(model));
        let next = || match self.months {
            0 => model.agenda.next(model.now).unwrap_or(today),
            _ => model.agenda.first_in(month).unwrap_or(month),
        };
        self.day.unwrap_or_else(next)
    }

    /// Whether the calendar was moved away from where it opens.
    pub fn is_elsewhere(&self) -> bool {
        self.months != 0 || self.day.is_some()
    }

    /// Go to a day on the calendar.
    pub fn pick_day(&mut self, day: Date, model: &Model) {
        let today = model.now.date();
        let months = |d: Date| d.year() as i32 * 12 + d.month() as i32;
        self.months = months(day) - months(today);
        self.day = Some(day);
        if let Some(PanelItem::Plan(_)) = self.item {
            self.item = Some(self.first_plan(model));
        }
    }

    /// Go some days forwards or backwards.
    pub fn step_day(&mut self, by: i32, model: &Model) {
        self.pick_day(self.day(model).saturating_add(by.days()), model);
    }

    /// Whether the whole day is listed, rather than only what comes next.
    pub fn is_listing(&self, model: &Model) -> bool {
        self.is_elsewhere() || matches!(self.item(model), Some(PanelItem::Plan(_)))
    }

    /// The first thing on the listed day that is not over yet.
    pub fn coming(&self, model: &Model) -> Option<usize> {
        model.agenda.on(self.day(model)).iter().position(|p| !p.is_over(model.now))
    }

    fn first_plan(&self, model: &Model) -> PanelItem {
        PanelItem::Plan(self.coming(model).unwrap_or(0))
    }

    /// Change how long the next timer will run. Larger steps land on multiples
    /// of themselves, as for the volume.
    pub fn step_minutes(&mut self, by: i32) {
        let (at, size) = (self.chosen() as i32, by.abs().max(1));
        let to = if by > 0 { (at / size + 1) * size } else { (at - 1).div_euclid(size) * size };
        self.choose(to.clamp(1, LONGEST as i32) as u32);
    }

    /// Go to the next longer or shorter length to choose from.
    pub fn step_preset(&mut self, by: i32) {
        let at = self.chosen();
        let next = if by > 0 {
            self.presets.iter().find(|m| **m > at)
        } else {
            self.presets.iter().rev().find(|m| **m < at)
        };
        if let Some(next) = next {
            self.choose(*next);
        }
    }

    /// Take this length for the next timer.
    pub fn choose(&mut self, minutes: u32) {
        self.minutes = minutes;
        self.typed.clear();
    }

    /// Minutes that a timer started now would run. None typed yet are 0.
    pub fn chosen(&self) -> u32 {
        if self.typed.is_empty() { self.minutes } else { minutes(&self.typed).unwrap_or(0) }
    }

    pub fn is_typing(&self) -> bool {
        !self.typed.is_empty()
    }

    /// What was typed so far.
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// Type a digit of the length, or the colon after the hours.
    pub fn type_time(&mut self, c: char) {
        let fits = match self.typed.split_once(':') {
            _ if c == ':' => !self.typed.is_empty() && self.typed.len() <= 2,
            Some((_, minutes)) => minutes.len() < 2,
            None => self.typed.len() < 4,
        };
        if fits && !(c == ':' && self.typed.contains(':')) {
            self.typed.push(c);
        }
    }

    /// Take back what was typed last, or all of it.
    pub fn untype(&mut self, all: bool) {
        self.typed.pop();
        if all {
            self.typed.clear();
        }
    }

    // ---- Time ----

    /// Let time pass. Returns whether anything visible changed.
    pub fn tick(&mut self, model: &Model, now: Instant) -> bool {
        let before = self.view();
        if self.place != (self.page, self.slide) {
            self.place = (self.page, self.slide);
            (self.came, self.hinted) = (Some(now), false);
        }
        // Once they are there they stay, as coming and going would distract.
        self.hinted |= self.hint_at().is_some_and(|at| now >= at);
        let over = |until: &mut Instant| now >= *until;
        self.echo.take_if(|(_, until)| over(until));
        self.adjusting.take_if(over);
        if !self.pinned {
            let flash = self.flash.take_if(|(_, until)| over(until));
            if flash.is_some() | self.workspaces.take_if(over).is_some() {
                // It may go away below a pointer at the edge.
                self.closed = Some(now);
            }
            if let Some((Flash::Note { id, .. }, _)) = flash {
                self.shown.push(id);
            }
        }
        let over = self.covered.extract_if(.., |(_, until)| now >= *until);
        self.shown.extend(over.map(|(id, _)| id));
        if self.workspaces_at.is_some_and(|at| now >= at) {
            self.show_workspaces(model, now);
            self.everywhere = self.workspaces.is_some();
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
                self.touch(now);
            }
        }
        if self.idle_at().is_some_and(|at| now >= at) {
            if self.is_modal() {
                self.close(now);
            } else {
                // Something else may cover the bar, and stays for its time.
                (self.page, self.hide_at, self.adjusting) = (View::Hidden, None, None);
                self.closed = Some(now);
            }
        }
        if matches!(self.view(), View::Hidden | View::Bar) && model.hypr.focused().is_some() {
            self.waiting.retain(|flash| flash.still_true(model));
            if !self.waiting.is_empty() {
                let first = self.waiting.iter().position(Flash::keeps_others_out);
                let flash = self.waiting.remove(first.unwrap_or(0));
                self.show_flash(flash, model, now);
            } else if self.view() == View::Hidden {
                self.next_note(model, now);
            }
        }
        if self.page == View::Panel && self.slide == Slide::Inbox {
            self.follow_inbox(model);
            // All of them are listed here. Those that are not to be kept still
            // get their time on screen.
            self.later.extend(self.covered.drain(..).map(|(id, _)| id));
            let kept = |id: u32| !model.note(id).is_some_and(|n| n.transient);
            self.shown.extend(self.later.extract_if(.., |id| kept(*id)));
        }
        self.view() != before
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let passing = [self.flash.as_ref().map(|(_, at)| *at), self.workspaces];
        let passing = passing.into_iter().filter(|_| !self.pinned);
        let edge = self.edge.as_ref().map(|(_, at)| *at);
        let echo = self.echo.as_ref().map(|(_, at)| *at);
        let hint = self.hint_at();
        [edge, echo, hint, self.adjusting, self.hide_at, self.workspaces_at, self.idle_at()]
            .into_iter()
            .chain(passing)
            .flatten()
            .chain(self.covered.iter().map(|(_, until)| *until))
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
    fn what_nobody_uses_closes() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.patience = Some(MS(5000));
        for command in
            [Command::Panel(None), Command::Launch(Mode::Apps), Command::Keys, Command::Peek]
        {
            ui.command(command, &m, t);
            if command == Command::Peek {
                // The pointer came, and rests there.
                ui.island_enter();
            }
            let view = ui.view();
            assert_ne!(view, View::Hidden);
            ui.tick(&m, t);
            // It has told its keys by then.
            ui.hinted = true;
            ui.touch(t + MS(3000));
            assert_eq!(ui.next_deadline(), Some(t + MS(8000)), "{view:?}");
            ui.tick(&m, t + MS(7990));
            assert_eq!(ui.view(), view);
            ui.tick(&m, t + MS(8000));
            assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None), "{view:?}");
        }
        // The pointer is still at the edge, and only brings it back by moving.
        ui.edge_enter("a", false, t + MS(8010));
        ui.tick(&m, t + MS(8500));
        assert_eq!(ui.view(), View::Hidden);
        ui.edge_enter("a", true, t + MS(9000));
        ui.tick(&m, t + MS(9200));
        assert_eq!(ui.view(), View::Bar);
        // Unless the settings say otherwise.
        ui.patience = None;
        ui.tick(&m, t + MS(60_000));
        assert_eq!(ui.view(), View::Bar);
    }

    #[test]
    fn who_hesitates_learns_the_keys() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.command(Command::Panel(Some(Slide::Time)), &m, t);
        ui.tick(&m, t);
        assert_eq!(ui.next_deadline(), Some(t + MS(1000)));
        // Who presses keys knows some already.
        ui.touch(t + MS(900));
        ui.tick(&m, t + MS(1800));
        assert!(!ui.hinted);
        ui.tick(&m, t + MS(1900));
        assert!(ui.hinted);
        // They do not come and go.
        ui.touch(t + MS(2000));
        ui.tick(&m, t + MS(2100));
        assert!(ui.hinted);
        // The next slide has others.
        ui.show_slide(Slide::System);
        ui.tick(&m, t + MS(2200));
        assert!(!ui.hinted);
        ui.tick(&m, t + MS(3200));
        assert!(ui.hinted);
    }

    #[test]
    fn the_welcome_stays_until_isle_is_used() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.show_flash(Flash::Welcome, &m, t);
        assert!(!ui.is_ghost(), "a click puts it away");
        // Something short goes first, and then it is back.
        ui.show_flash(Flash::Volume, &m, t + MS(1000));
        assert_eq!(ui.flash(), Some(&Flash::Volume));
        ui.tick(&m, t + MS(2400));
        assert_eq!(ui.flash(), Some(&Flash::Welcome));
        ui.command(Command::Launch(Mode::Apps), &m, t + MS(3000));
        ui.close(t + MS(4000));
        ui.tick(&m, t + MS(4000));
        assert_eq!((ui.view(), ui.flash()), (View::Hidden, None));
        // Nobody has to do anything about it.
        ui.show_flash(Flash::Welcome, &m, t + MS(5000));
        ui.tick(&m, t + MS(35_000));
        assert_eq!(ui.view(), View::Hidden);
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
        ui.workspace_changed(&m, true, t);
        assert_eq!(ui.view(), View::Workspaces);
        ui.tick(&m, t + MS(6000));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn only_holding_the_key_shows_them_on_every_monitor() {
        let (mut ui, t) = ui();
        let m = model(false);
        // A quick switch is about the monitor one is on.
        ui.command(Command::Hold, &m, t);
        ui.command(Command::Combo, &m, t + MS(50));
        ui.workspace_changed(&m, true, t + MS(60));
        assert_eq!((ui.view(), ui.is_everywhere()), (View::Workspaces, false));
        ui.command(Command::Release, &m, t + MS(100));

        // Holding the key while they are still there brings the others.
        ui.command(Command::Hold, &m, t + MS(300));
        ui.tick(&m, t + MS(400));
        assert!(!ui.is_everywhere());
        ui.tick(&m, t + MS(530));
        assert!(ui.is_everywhere());
        // They stay for a switch, and all go together.
        ui.command(Command::Combo, &m, t + MS(900));
        ui.workspace_changed(&m, true, t + MS(910));
        assert!(ui.is_everywhere());
        ui.command(Command::Release, &m, t + MS(1000));
        ui.tick(&m, t + MS(2000));
        assert!(ui.is_everywhere());
        ui.tick(&m, t + MS(2200));
        assert_eq!((ui.view(), ui.is_everywhere()), (View::Hidden, false));

        // The next switch starts over.
        ui.workspace_changed(&m, true, t + MS(5000));
        assert_eq!((ui.view(), ui.is_everywhere()), (View::Workspaces, false));
    }

    #[test]
    fn a_shortcut_does_not_show_the_workspaces() {
        let (mut ui, t) = ui();
        let m = model(false);
        // The main key often stays down for a while after the other one.
        ui.command(Command::Hold, &m, t);
        ui.command(Command::Combo, &m, t + MS(80));
        ui.tick(&m, t + MS(900));
        assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None));
        // The next one goes to another workspace.
        ui.command(Command::Combo, &m, t + MS(1000));
        ui.workspace_changed(&m, true, t + MS(1010));
        ui.tick(&m, t + MS(3000));
        assert_eq!(ui.view(), View::Workspaces, "they stay while the key is down");
        // And one after that does something else, so they make way.
        ui.command(Command::Combo, &m, t + MS(3000));
        ui.tick(&m, t + MS(3600));
        assert_eq!(ui.view(), View::Hidden);
        ui.command(Command::Release, &m, t + MS(4000));
        ui.workspace_changed(&m, false, t + MS(4100));
        assert_eq!(ui.view(), View::Hidden);

        // Locking the screen swallows the release.
        ui.command(Command::Hold, &m, t + MS(5000));
        ui.command(Command::Combo, &m, t + MS(5080));
        ui.workspace_changed(&m, false, t + MS(60_000));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn help_goes_back_to_what_it_covers() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.dnd = Some(false);
        ui.command(Command::Keys, &m, t);
        assert_eq!((ui.view(), ui.help(), ui.is_modal()), (View::Help, Help::Anywhere, true));
        ui.turn_help(-1);
        assert_eq!(ui.help(), Help::Launcher);
        ui.turn_help(1);
        assert_eq!(ui.help(), Help::Anywhere);
        ui.command(Command::Keys, &m, t);
        assert_eq!(ui.view(), View::Hidden);

        // It begins with the keys for what was open, which stays as it is.
        ui.command(Command::Launch(Mode::Pdf), &m, t);
        ui.launcher.insert("x", None);
        ui.command(Command::Keys, &m, t);
        assert_eq!((ui.view(), ui.help()), (View::Help, Help::Launcher));
        ui.command(Command::Keys, &m, t);
        assert_eq!((ui.view(), ui.launcher.mode()), (View::Launcher, Mode::Pdf));
        assert_eq!(ui.launcher.query(), "x");

        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        ui.focus(PanelItem::Dnd);
        ui.command(Command::Keys, &m, t);
        assert_eq!(ui.help(), Help::Panel);
        ui.command(Command::Keys, &m, t);
        assert_eq!((ui.view(), ui.item(&m)), (View::Panel, Some(PanelItem::Dnd)));

        // Closing it closes everything.
        ui.command(Command::Keys, &m, t);
        ui.close(t);
        ui.command(Command::Keys, &m, t);
        ui.command(Command::Keys, &m, t);
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn names_keys_as_they_are_on_the_keyboard() {
        let key = |mods, name: &str| Shortcut {
            command: "apps".into(),
            mods,
            name: name.into(),
            tab: None,
        };
        let text = |s: Shortcut, bare| (s.mods(bare), s.key());
        assert_eq!(text(key(64, "slash"), true), (String::new(), "/".into()));
        assert_eq!(text(key(65, "P"), true), ("shift".into(), "p".into()));
        assert_eq!(text(key(65, "P"), false), ("super shift".into(), "p".into()));
        assert_eq!(text(key(64, "SUPER_L"), true), (String::new(), "hold".into()));
        assert_eq!(text(key(12, "F1"), false), ("ctrl alt".into(), "f1".into()));
        assert_eq!(text(key(0, "ALT_L"), false), ("alt".into(), "hold".into()));
        assert!(key(0, "SUPER_L").has_super() && !key(0, "CONTROL_L").has_super());
    }

    #[test]
    fn slides_skip_what_is_missing() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        ui.command(Command::Panel(None), &m, t);
        let calendar = Some(PanelItem::Calendar);
        assert_eq!((ui.view(), ui.slide(), ui.item(&m)), (View::Panel, Slide::Time, calendar));
        ui.turn(1, &m);
        assert_eq!((ui.slide(), ui.item(&m)), (Slide::Timer, Some(PanelItem::Timer)));
        ui.turn(1, &m);
        assert_eq!(ui.slide(), Slide::System);
        ui.turn(1, &m);
        assert_eq!((ui.slide(), ui.item(&m)), (Slide::Load, None));
        ui.turn(1, &m);
        assert_eq!(ui.slide(), Slide::Time, "no player and no audio yet");
        m.audio = Some(audio(0.5));
        ui.turn(-1, &m);
        assert_eq!(ui.slide(), Slide::Sound);
        // Asking for one by name shows it even if it is empty.
        ui.command(Command::Panel(Some(Slide::Music)), &m, t);
        assert_eq!((ui.slide(), ui.slides(&m).len()), (Slide::Music, 6));
        ui.command(Command::Panel(Some(Slide::Music)), &m, t);
        assert_eq!(ui.view(), View::Hidden, "the same shortcut closes it");
    }

    #[test]
    fn pages_through_the_tabs_from_the_settings() {
        let (mut ui, t) = ui();
        let m = model(false);
        let own = Slide::Own("weather");
        let panel = |slide| Command::Panel(slide);
        // Music has nothing to show without a player.
        ui.tabs = vec![Slide::Music, own, Slide::Load];
        ui.command(panel(None), &m, t);
        assert_eq!((ui.slide(), ui.slides(&m)), (own, vec![own, Slide::Load]));
        assert!(ui.is_after(Slide::Load, own) && !ui.is_after(own, Slide::Load));
        ui.turn(1, &m);
        ui.turn(1, &m);
        assert_eq!(ui.slide(), own, "around the end");
        // One that is not listed comes last, for as long as it is open.
        ui.command(panel(Some(Slide::System)), &m, t);
        assert_eq!(ui.slides(&m), [own, Slide::Load, Slide::System]);
        assert!(ui.is_after(Slide::System, Slide::Load));
        ui.turn(1, &m);
        assert_eq!((ui.slide(), ui.slides(&m).len()), (own, 2));
        ui.command(panel(Some(Slide::System)), &m, t);
        ui.command(panel(Some(Slide::System)), &m, t);
        ui.command(panel(None), &m, t);
        assert_eq!(ui.slide(), own, "it was only there because someone asked");
        // With nothing else, an empty one is better than none.
        ui.command(panel(None), &m, t);
        ui.tabs = vec![Slide::Music];
        ui.command(panel(None), &m, t);
        assert_eq!((ui.view(), ui.slide()), (View::Panel, Slide::Music));
        ui.turn(1, &m);
        assert_eq!(ui.slide(), Slide::Music);
    }

    #[test]
    fn plans_are_listed_for_the_day_on_the_calendar() {
        use PanelItem::*;
        let (m, mut ui) = crate::preview::sample("plans").unwrap();
        let today = date(2027, 1, 4);
        assert_eq!((ui.day(&m), ui.coming(&m)), (today, Some(0)));
        let go = |ui: &mut Ui, down| {
            ui.step_item(0, down, &m);
            ui.item(&m).unwrap()
        };
        assert!(!ui.is_listing(&m), "only what comes next");
        assert_eq!([go(&mut ui, 1), go(&mut ui, 1)], [Plan(0), Plan(1)]);
        assert!(ui.is_listing(&m));
        // From day to day, also those with nothing on them.
        ui.step_day(1, &m);
        assert_eq!((ui.day(&m), ui.item(&m)), (date(2027, 1, 5), Some(Plan(0))));
        assert_eq!(go(&mut ui, 1), Plan(0), "nothing below it");
        ui.step_day(-5, &m);
        assert_eq!((ui.day(&m), ui.month(&m)), (date(2026, 12, 31), date(2026, 12, 1)));
        // Turning the month goes to the first day with something planned.
        ui.turn_month(2);
        assert_eq!(ui.day(&m), date(2027, 2, 9));
        ui.turn_month(2);
        assert_eq!(ui.day(&m), date(2027, 4, 1), "nothing in April");
        ui.turn_month(0);
        assert_eq!((ui.day(&m), ui.is_elsewhere()), (today, false));
    }

    #[test]
    fn what_is_over_is_skipped() {
        let (mut m, mut ui) = crate::preview::sample("plans").unwrap();
        m.now = date(2027, 1, 4).at(12, 0, 0, 0);
        ui.step_item(0, 1, &m);
        assert_eq!(ui.item(&m), Some(PanelItem::Plan(1)));
        ui.step_item(0, -1, &m);
        assert_eq!(ui.item(&m), Some(PanelItem::Plan(0)), "but can be reached");
        m.now = date(2027, 1, 4).at(15, 30, 0, 0);
        assert_eq!(ui.day(&m), date(2027, 1, 6), "the day is over");
        // The account was removed.
        m.apply(Event::Agenda(Vec::new()));
        assert_eq!(ui.item(&m), Some(PanelItem::Calendar));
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
    fn what_goes_by_itself_does_not_bring_the_bar() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.show_flash(Flash::Volume, &m, t);
        ui.tick(&m, t + MS(1500));
        // The pointer was on the line all the time.
        ui.edge_enter("a", false, t + MS(1510));
        ui.tick(&m, t + MS(2000));
        assert_eq!(ui.view(), View::Hidden);
        ui.workspace_changed(&m, true, t + MS(5000));
        ui.tick(&m, t + MS(6300));
        ui.edge_enter("a", false, t + MS(6310));
        ui.tick(&m, t + MS(7000));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn a_click_on_the_clock_opens_the_time() {
        let (mut ui, t) = ui();
        let m = model(false);
        ui.edge_enter("b", false, t);
        ui.open_time("b");
        let time = (View::Panel, Slide::Time, "b");
        assert_eq!((ui.view(), ui.slide(), ui.monitor.as_str()), time);
        // The bar that was on its way does not get in between.
        ui.tick(&m, t + MS(200));
        assert_eq!((ui.view(), ui.slide(), ui.monitor.as_str()), time);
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
        assert_eq!(seen, [Flash::BatteryLow(10), Flash::BatteryLow(5), Flash::TimerDone]);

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
        ui.workspace_changed(&m, false, t);
        assert_eq!(ui.view(), View::Hidden);
        // The bar does not follow the focus to another monitor.
        ui.edge_enter("a", true, t);
        ui.tick(&m, t + MS(130));
        ui.command(Command::Hold, &m, t + MS(200));
        m.hypr.monitors[0].focused = false;
        m.hypr.monitors[1].focused = true;
        ui.workspace_changed(&m, false, t + MS(300));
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
    fn lengths_can_be_typed_and_chosen() {
        let read = ["25", "90", "1:30", "1:", ":45", "5000"].map(minutes);
        assert_eq!(read, [Some(25), Some(90), Some(90), Some(60), Some(45), Some(1439)]);
        for wrong in ["", "0", ":", "0:00", "x", "1:x", "-5"] {
            assert_eq!(minutes(wrong), None, "{wrong:?}");
        }
        let (mut ui, _) = ui();
        ui.presets = vec![5, 15, 25, 45, 60];
        let mut go = |by| {
            ui.step_preset(by);
            ui.chosen()
        };
        assert_eq!([go(1), go(-1), go(-1), go(1)], [60, 45, 25, 45]);
        let typed = |ui: &mut Ui, text: &str| {
            ui.untype(true);
            text.chars().for_each(|c| ui.type_time(c));
            ui.chosen()
        };
        assert_eq!(
            [typed(&mut ui, "25"), typed(&mut ui, "1:30"), typed(&mut ui, "0")],
            [25, 90, 0]
        );
        assert_eq!(typed(&mut ui, ":1::305"), 90, "what makes no sense is left out");
        ui.step_preset(-1);
        assert_eq!((ui.chosen(), ui.is_typing()), (60, false), "goes on from there");
        typed(&mut ui, "12");
        ui.show_slide(Slide::Timer);
        assert_eq!(ui.chosen(), 60, "typed, but not taken");
    }

    #[test]
    fn a_timer_knows_how_much_of_it_is_over() {
        let mut m = model(false);
        m.unix = 1000;
        m.set_timer(Some(Timer::Running(1600)));
        assert_eq!((m.timer_length, m.timer_ran()), (600, 0.0));
        m.unix = 1300;
        m.set_timer(Some(Timer::Paused(299)));
        assert_eq!(m.timer_length, 600);
        m.set_timer(Some(Timer::Paused(599)));
        assert_eq!(m.timer_length, 900, "five minutes more");
        assert_eq!(m.timer_minutes(), Some(15), "all of it, to start again");
        m.set_timer(Some(Timer::Done));
        assert_eq!(m.timer_minutes(), None);
        m.set_timer(Some(Timer::Running(1300 + 60)));
        assert_eq!(m.timer_length, 60, "another one");
    }

    #[test]
    fn the_end_of_the_timer_stays_until_someone_has_seen_it() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.timer = Some(Timer::Done);
        ui.show_flash(Flash::TimerDone, &m, t);
        m.timer = None;
        ui.tick(&m, t + MS(3_600_000));
        assert_eq!(ui.flash(), Some(&Flash::TimerDone));
        assert!(!ui.is_ghost(), "there is something to click");
        // Others get their turn, and then it is back.
        let t = t + MS(3_600_000);
        ui.show_flash(Flash::Volume, &m, t);
        assert_eq!(ui.flash(), Some(&Flash::Volume));
        ui.tick(&m, t + MS(1400));
        assert_eq!(ui.flash(), Some(&Flash::TimerDone));
        ui.show_flash(Flash::BatteryLow(10), &m, t + MS(1500));
        m.battery = Some(Battery { percent: 9, plugged: false, charging: false, minutes: None });
        assert_eq!(ui.flash(), Some(&Flash::BatteryLow(10)));
        ui.tick(&m, t + MS(7600));
        assert_eq!(ui.flash(), Some(&Flash::TimerDone));
        // Also if the main key of the shortcut has covered it.
        ui.command(Command::Hold, &m, t + MS(8000));
        ui.tick(&m, t + MS(8300));
        assert_eq!(ui.view(), View::Workspaces);
        assert!(ui.end_alarm(t + MS(8400)) && !ui.end_alarm(t + MS(8400)));
        ui.command(Command::Release, &m, t + MS(8500));
        ui.tick(&m, t + MS(9500));
        assert_eq!(ui.view(), View::Hidden);
        // Another timer is news enough.
        ui.warn(Flash::TimerDone);
        m.timer = Some(Timer::Running(m.unix + 60));
        ui.tick(&m, t + MS(9600));
        assert_eq!(ui.view(), View::Hidden);
    }

    #[test]
    fn attention_is_called_for_once() {
        let mut m = model(false);
        let hypr = |calls: &[&str]| {
            let call = |app: &&str| Call {
                window: format!("0x{app}"),
                app: app.to_string(),
                workspace: "3".into(),
                links: 0,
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
    fn a_link_says_where_it_went() {
        let mut m = model(false);
        m.dnd = Some(true);
        let hypr = |links| {
            let (window, app, workspace) = ("0x1".into(), "zen".into(), "3".into());
            let calls = vec![Call { window, app, workspace, links }];
            Event::Hypr(Hypr { calls, ..model(false).hypr })
        };
        let flash = Flash::Urgent { app: "zen".into(), workspace: "3".into(), more: 0 };
        assert_eq!(m.apply(hypr(1)), Some(flash.clone()));
        assert_eq!(m.apply(hypr(1)), None);
        assert_eq!(m.apply(hypr(2)), Some(flash), "nobody went there, but it is another link");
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
        assert_eq!((step(0.98, 5), step(1.0, 5)), (100, 105));
        assert_eq!((step(0.03, -5), step(0.0, -5)), (0, 0));
        assert_eq!((step(1.5252, 5), step(1.5252, -5)), (155, 150));
    }

    /// Turn the volume by some percent, as the shell does.
    fn turn(m: &mut Model, by: i32, now: Instant) -> (i32, Push) {
        let to = m.audio.as_ref().unwrap().stepped(by);
        let (to, push) = m.turn_volume(to, now);
        m.set_volume(to, now);
        (m.audio.as_ref().unwrap().percent(), push)
    }

    #[test]
    fn insisting_breaks_the_wall_at_100_percent() {
        let t = Instant::now();
        let mut m = model(false);
        m.audio = Some(audio(0.93));
        assert_eq!(turn(&mut m, 5, t), (95, Push::Free));
        assert_eq!(turn(&mut m, 5, t + MS(200)), (100, Push::Free));
        assert_eq!(turn(&mut m, 5, t + MS(400)), (100, Push::Hit));
        assert_eq!((m.wall.hits(), m.wall.remark()), (1, None), "once can happen to anyone");
        assert_eq!(turn(&mut m, 5, t + MS(600)), (100, Push::Hit));
        assert_eq!((m.wall.hits(), m.wall.remark()), (2, Some(REMARKS[0].0)));
        assert_eq!(turn(&mut m, 5, t + MS(800)), (105, Push::Broke));
        assert_eq!((m.wall.hits(), m.wall.remark()), (0, Some(REMARKS[0].1)));

        // It stays broken down to 100%, and there is an end to it.
        assert_eq!(turn(&mut m, -5, t + MS(1000)), (100, Push::Free));
        for i in 0..10 {
            assert_eq!(turn(&mut m, 5, t + MS(1200 + i * 40)).1, Push::Free);
        }
        assert_eq!(m.audio.as_ref().unwrap().percent(), 150);
        assert_eq!(turn(&mut m, 5, t + MS(2000)), (153, Push::Free));
        assert_eq!(turn(&mut m, 5, t + MS(2200)), (153, Push::Hit));

        // Below that it heals, and has something else to say.
        (0..12).for_each(|_| _ = turn(&mut m, -5, t + MS(3000)));
        assert_eq!(turn(&mut m, 5, t + MS(3200)), (100, Push::Free));
        turn(&mut m, 5, t + MS(3400));
        assert_eq!(turn(&mut m, 5, t + MS(3600)), (100, Push::Hit));
        assert_eq!(m.wall.remark(), Some(REMARKS[1].0));
    }

    #[test]
    fn nobody_breaks_the_wall_by_accident() {
        let t = Instant::now();
        let mut m = model(false);
        m.audio = Some(audio(0.9));
        // Holding the key down: a pause after the first press, then repeats.
        turn(&mut m, 5, t);
        for i in 0..100 {
            turn(&mut m, 5, t + MS(600 + i * 40));
        }
        assert_eq!(m.audio.as_ref().unwrap().percent(), 100);
        // It is as strong as before after a while.
        let later = t + MS(10_000);
        turn(&mut m, 5, later);
        turn(&mut m, 5, later + MS(300));
        assert_eq!(m.wall.hits(), 2);
        let due = m.next_deadline().unwrap();
        m.settle_volume(due);
        m.settle_volume(later + MS(3000));
        assert_eq!((m.wall.hits(), m.wall.remark()), (0, None));
        assert_eq!(turn(&mut m, 5, later + MS(3100)), (100, Push::Hit));

        // Turning it up while it is muted only brings the sound back.
        m.audio.as_mut().unwrap().muted = true;
        assert_eq!(turn(&mut m, 5, later + MS(3400)), (100, Push::Free));
        // What something else has set higher is no reason to cut it.
        m.audio = Some(audio(1.2));
        assert_eq!(turn(&mut m, 5, later + MS(4000)), (125, Push::Free));
        m.audio = Some(audio(1.8));
        assert_eq!(turn(&mut m, 5, later + MS(4500)), (180, Push::Hit));
        assert_eq!(turn(&mut m, -5, later + MS(5000)), (175, Push::Free));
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
    fn late_echoes_do_not_move_the_light_back() {
        let t = Instant::now();
        let mut m = model(false);
        let light = |level| Light { level, max: 100 };
        m.apply(Event::Brightness(light(80)));
        for (i, to) in [70, 60, 50].into_iter().enumerate() {
            m.set_light(light(to), t + MS(i as u64 * 20));
        }
        // The first of them was not replaced in time.
        assert_eq!(m.apply(Event::Brightness(light(70))), None);
        assert_eq!(m.brightness, Some(light(50)));
        assert_eq!(m.apply(Event::Brightness(light(50))), None);
        m.settle_light(t + MS(3000));
        assert_eq!((m.brightness, m.next_deadline()), (Some(light(50)), None));
        let brighter = Flash::Brightness(light(90).seen());
        assert_eq!(m.apply(Event::Brightness(light(90))), Some(brighter), "by someone else");
        // What the system never did is not shown for long.
        m.set_light(light(20), t + MS(4000));
        m.apply(Event::Brightness(light(90)));
        assert_eq!(m.brightness, Some(light(20)));
        m.settle_light(t + MS(4000) + GIVE_UP);
        assert_eq!(m.brightness, Some(light(90)));
    }

    #[test]
    fn light_changes_in_even_steps() {
        let stepped = |level, max, by| Light { level, max }.stepped(by).level;
        // The same as `brightnessctl -e4 -n2 set 5%+`.
        assert_eq!((stepped(30, 100, 5), stepped(30, 100, -5)), (39, 23));
        assert_eq!((stepped(100, 100, 5), stepped(95, 100, 5)), (100, 100));
        // It never goes out, and never gets stuck on the way back.
        assert_eq!((stepped(2, 100, -5), stepped(3, 100, -50)), (2, 2));
        assert_eq!((stepped(2, 100, 1), stepped(0, 100, 5)), (3, 1));
        assert_eq!((stepped(0, 100, -5), stepped(1, 255, -5)), (0, 1));
        let screen = Light { level: 625, max: 10_000 };
        assert_eq!((screen.seen(), screen.at(0.5)), (0.5, screen));
        // Nor does dragging turn it off.
        assert_eq!((screen.at(0.0).level, screen.at(1.0).level), (200, 10_000));
    }

    #[test]
    fn the_light_comes_first_but_has_no_focus_yet() {
        let (mut ui, t) = ui();
        let mut m = model(false);
        m.hypr.layouts.clear();
        ui.command(Command::Panel(Some(Slide::System)), &m, t);
        assert_eq!(ui.item(&m), None);
        m.brightness = Some(Light { level: 50, max: 100 });
        assert_eq!(ui.item(&m), Some(PanelItem::Light), "there is nothing else");
        m.dnd = Some(false);
        assert_eq!(ui.item(&m), Some(PanelItem::Dnd));
        ui.step_item(0, -1, &m);
        assert_eq!(ui.item(&m), Some(PanelItem::Light));
        // The gauge itself is the answer there, and nowhere else.
        ui.show_flash(Flash::Brightness(0.5), &m, t);
        assert!(ui.echo().is_none());
        ui.show_slide(Slide::Time);
        ui.show_flash(Flash::Brightness(0.5), &m, t);
        assert!(ui.echo().is_some());
    }

    #[test]
    fn going_to_another_workspace_shows_where_one_is() {
        let (mut ui, t) = ui();
        let m = model(false);
        // Without the key, as by a swipe.
        ui.workspace_changed(&m, true, t);
        ui.tick(&m, t + MS(1100));
        assert_eq!(ui.view(), View::Workspaces);
        ui.tick(&m, t + MS(1300));
        assert_eq!(ui.view(), View::Hidden);

        // With a quick shortcut it takes as long.
        let t = t + MS(5000);
        ui.command(Command::Hold, &m, t);
        ui.command(Command::Combo, &m, t + MS(50));
        ui.workspace_changed(&m, true, t + MS(60));
        ui.command(Command::Release, &m, t + MS(100));
        ui.tick(&m, t + MS(1200));
        assert_eq!(ui.view(), View::Workspaces);
        ui.tick(&m, t + MS(1300));
        assert_eq!(ui.view(), View::Hidden);

        // The pointer went to another monitor, which one sees anyway.
        let t = t + MS(5000);
        ui.workspace_changed(&m, false, t);
        assert_eq!(ui.view(), View::Hidden);
        // Nothing covers a film or a game without being asked.
        ui.workspace_changed(&model(true), true, t);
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
        let light = |level| Light { level, max: 100 };
        assert_eq!(m.apply(Event::Brightness(light(50))), None);
        let brighter = Flash::Brightness(light(60).seen());
        assert_eq!(m.apply(Event::Brightness(light(60))), Some(brighter));
        assert_eq!(m.apply(Event::Brightness(light(60))), None);
    }

    #[test]
    fn devices_keep_their_state_and_the_focus() {
        let device =
            |path: &str, connected| Device { path: path.into(), connected, ..Device::default() };
        let mut m = model(false);
        m.apply(Event::Devices(vec![device("a", false), device("b", false)]));
        m.devices[1].busy = true;
        // News about another one, such as its battery.
        m.apply(Event::Devices(vec![device("a", true), device("b", false)]));
        assert!(m.devices[1].busy);
        m.apply(Event::Devices(vec![device("a", true), device("b", true)]));
        assert!(!m.devices[1].busy);
        m.devices[0].busy = true;
        m.apply(Event::DeviceDone("a".into()));
        assert!(!m.devices[0].busy);

        let (mut ui, _) = ui();
        let paths = |all: &[&str]| all.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        ui.focus(PanelItem::Device(1));
        ui.follow_device(&paths(&["a", "b"]), &paths(&["a", "a2", "b"]));
        assert_eq!(ui.item, Some(PanelItem::Device(2)));
        ui.follow_device(&paths(&["a", "a2", "b"]), &paths(&["a", "a2"]));
        assert_eq!(ui.item, None);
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
            app: "spotify".into(),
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

    // ---- Notifications ----

    fn note(id: u32) -> Note {
        Note { id, title: format!("note {id}"), default: true, ..Note::default() }
    }

    fn with_notes(ids: &[u32]) -> Model {
        let mut m = model(false);
        ids.iter().for_each(|id| drop(m.add_note(note(*id))));
        m
    }

    #[test]
    fn notifications_come_and_go() {
        let (mut ui, t) = ui();
        let m = with_notes(&[1, 2]);
        ui.show_note(1, &m, t);
        assert_eq!((ui.note(), ui.is_ghost(), ui.monitor.as_str()), (Some(1), false, "a"));
        ui.show_note(2, &m, t + MS(100));
        assert_eq!((ui.note(), ui.covered()), (Some(2), 1), "the newest is on top");
        ui.tick(&m, t + MS(4000));
        assert_eq!(ui.note(), Some(2));
        ui.tick(&m, t + MS(5000));
        assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None));
        assert_eq!(ui.take_shown(), [2, 1]);
        assert!(ui.take_shown().is_empty());
    }

    #[test]
    fn the_one_below_gets_its_turn() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[1, 2, 3]);
        [1, 2, 3].iter().for_each(|id| ui.show_note(*id, &m, t));
        m.remove_note(2);
        ui.forget_note(2, &m, t);
        assert_eq!((ui.note(), ui.covered()), (Some(3), 1));
        m.remove_note(3);
        ui.forget_note(3, &m, t);
        assert_eq!((ui.note(), ui.covered()), (Some(1), 0));
        m.remove_note(1);
        ui.forget_note(1, &m, t);
        ui.tick(&m, t);
        assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None));
    }

    #[test]
    fn reading_is_not_interrupted() {
        let (mut ui, t) = ui();
        let m = with_notes(&[1, 2]);
        ui.show_note(1, &m, t);
        assert!(!ui.is_reading());
        ui.island_hover();
        assert!(ui.is_reading());
        ui.show_note(2, &m, t + MS(100));
        ui.tick(&m, t + MS(60_000));
        assert_eq!((ui.note(), ui.covered()), (Some(1), 1));
        ui.show_note(1, &m, t + MS(60_000));
        assert!(ui.is_reading(), "a new version of the same one");
        ui.island_leave(t + MS(61_000));
        ui.tick(&m, t + MS(62_000));
        assert_eq!(ui.note(), Some(1), "there is a moment to come back");
        ui.tick(&m, t + MS(65_000));
        assert_eq!((ui.note(), ui.covered(), ui.is_reading()), (Some(2), 0, false));
    }

    #[test]
    fn urgent_ones_stay_on_top() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[1, 2]);
        m.add_note(Note { urgency: notes::Urgency::Critical, ..note(3) });
        ui.show_note(1, &m, t);
        ui.show_note(3, &m, t);
        ui.show_note(2, &m, t);
        ui.tick(&m, t + MS(600_000));
        assert_eq!((ui.note(), ui.covered()), (Some(3), 1), "the first one had its time");
        // Something short comes in between, and gives the place back.
        ui.show_flash(Flash::Volume, &m, t + MS(600_000));
        assert_eq!((ui.view(), ui.note()), (View::Flash, None));
        ui.tick(&m, t + MS(605_000));
        assert_eq!(ui.note(), Some(3));
    }

    #[test]
    fn notifications_wait_behind_what_the_user_opened() {
        let (mut ui, t) = ui();
        let m = with_notes(&[1]);
        ui.command(Command::Launch(Mode::Apps), &m, t);
        ui.show_note(1, &m, t);
        assert_eq!((ui.view(), ui.note()), (View::Launcher, None));
        ui.tick(&m, t + MS(60_000));
        assert_eq!(ui.view(), View::Launcher);
        ui.close(t + MS(60_000));
        ui.tick(&m, t + MS(60_000));
        assert_eq!(ui.note(), Some(1));

        // Whoever opens the inbox has seen them all.
        ui.command(Command::Panel(Some(Slide::Inbox)), &m, t + MS(60_100));
        ui.tick(&m, t + MS(60_100));
        assert_eq!((ui.view(), ui.slide()), (View::Panel, Slide::Inbox));
        ui.close(t + MS(70_000));
        ui.tick(&m, t + MS(70_000));
        assert_eq!((ui.note(), ui.view()), (None, View::Hidden));
    }

    #[test]
    fn the_inbox_scrolls_along() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[1, 2, 3, 4, 5, 6, 7]);
        ui.command(Command::Panel(Some(Slide::Inbox)), &m, t);
        let at = |ui: &Ui, m: &Model| (ui.item(m).and_then(PanelItem::note), ui.inbox_page(m));
        assert_eq!(at(&ui, &m), (Some(7), 0..5));
        (0..5).for_each(|_| ui.step_item(0, 1, &m));
        ui.tick(&m, t);
        assert_eq!(at(&ui, &m), (Some(2), 1..6));
        m.add_note(note(8));
        ui.show_note(8, &m, t);
        ui.tick(&m, t);
        assert_eq!(at(&ui, &m), (Some(2), 2..7), "a new one does not move the focus");
        for (gone, next) in [(2, 1), (1, 3)] {
            ui.step_off(gone, &m);
            m.remove_note(gone);
            ui.forget_note(gone, &m, t);
            ui.tick(&m, t);
            assert_eq!(ui.item(&m).and_then(PanelItem::note), Some(next));
        }
        assert_eq!(ui.inbox_page(&m), 1..6);
        m.notes.clear();
        ui.tick(&m, t);
        assert_eq!(at(&ui, &m), (None, 0..0));
    }

    #[test]
    fn old_notifications_make_room() {
        let mut m = model(false);
        let gone: Vec<u32> = (1..=52).flat_map(|id| m.add_note(note(id))).collect();
        assert_eq!((gone, m.notes.len()), (vec![1, 2], notes::MOST));
        assert!(m.add_note(note(30)).is_empty(), "a new version takes no room");
        assert_eq!(m.notes.last().unwrap().id, 30);
    }

    #[test]
    fn nothing_is_told_twice() {
        let mut m = model(false);
        let from = |app: &str| Note { app: app.into(), ..note(1) };
        let players = ["spotify".to_owned()];
        let told = |m: &Model, app| m.is_told(&from(app), "timer", &players);
        let text = |title: &str| Note { title: title.into(), ..from("Spotify") };
        assert!(!told(&m, "timer") && !told(&m, "Spotify"));
        m.timer = Some(Timer::Running(m.unix + 60));
        assert!(!told(&m, "timer"));
        m.timer = Some(Timer::Running(m.unix));
        assert!(told(&m, "timer"));
        m.timer = Some(Timer::Done);
        m.player = Some(Player {
            app: "spotify".into(),
            id: String::new(),
            title: "note 1".into(),
            artist: String::new(),
            album: String::new(),
            playing: true,
            length: Duration::ZERO,
            position: Duration::ZERO,
            since: Instant::now(),
        });
        assert!(told(&m, "timer") && told(&m, "Spotify") && !told(&m, "Mail"));
        assert!(!m.is_told(&text("Your plan ends soon"), "timer", &players));
    }

    fn timed(id: u32, ms: u64, transient: bool) -> Note {
        Note { asked: Some(MS(ms)), transient, ..note(id) }
    }

    #[test]
    fn each_notification_keeps_its_own_time() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[]);
        m.add_note(timed(1, 20_000, true));
        m.add_note(timed(2, 0, false));
        m.add_note(note(3));
        ui.show_note(2, &m, t);
        ui.show_note(1, &m, t + MS(1000));
        ui.show_note(3, &m, t + MS(2000));
        ui.tick(&m, t + MS(7000));
        assert_eq!((ui.note(), ui.take_shown()), (Some(1), vec![3]));
        ui.tick(&m, t + MS(20_900));
        assert_eq!(ui.note(), Some(1));
        ui.tick(&m, t + MS(21_100));
        assert_eq!((ui.note(), ui.take_shown()), (Some(2), vec![1]));
        ui.tick(&m, t + MS(900_000));
        assert_eq!(ui.note(), Some(2), "until someone acts");
    }

    #[test]
    fn what_is_not_kept_gets_its_turn_on_screen() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[]);
        [1, 2].iter().for_each(|id| drop(m.add_note(timed(*id, 2000, true))));
        ui.command(Command::Panel(Some(Slide::Sound)), &m, t);
        [1, 2].iter().for_each(|id| ui.show_note(*id, &m, t));
        ui.close(t);
        ui.tick(&m, t);
        assert_eq!((ui.note(), ui.covered()), (Some(2), 1));
        ui.tick(&m, t + MS(2000));
        assert_eq!((ui.note(), ui.take_shown()), (Some(1), vec![2]));
        ui.tick(&m, t + MS(4000));
        assert_eq!((ui.note(), ui.take_shown()), (None, vec![1]));

        // One that comes while the inbox is open appears after that.
        ui.command(Command::Panel(Some(Slide::Inbox)), &m, t + MS(5000));
        ui.show_note(1, &m, t + MS(5000));
        ui.tick(&m, t + MS(5000));
        assert!(ui.take_shown().is_empty());
        ui.close(t + MS(6000));
        ui.tick(&m, t + MS(6000));
        assert_eq!(ui.note(), Some(1));
    }

    #[test]
    fn do_not_disturb_silences_those_that_wait() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[1, 2]);
        m.add_note(Note { urgency: notes::Urgency::Critical, ..note(3) });
        [1, 3, 2].iter().for_each(|id| ui.show_note(*id, &m, t));
        m.dnd = Some(true);
        ui.show_flash(Flash::Dnd(true), &m, t);
        ui.tick(&m, t + MS(3000));
        assert_eq!((ui.note(), ui.covered()), (Some(3), 0));
        m.remove_note(3);
        ui.forget_note(3, &m, t + MS(3000));
        ui.tick(&m, t + MS(3000));
        assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None));
    }

    #[test]
    fn notices_make_way_for_notifications() {
        let (mut ui, t) = ui();
        let m = with_notes(&[1]);
        ui.show_note(1, &m, t);
        ui.island_hover();
        ui.show_flash(Flash::Net, &m, t);
        assert!(ui.is_reading());
        // An answer to a key does come, and goes again below a resting pointer.
        ui.show_flash(Flash::Layout, &m, t);
        assert_eq!(ui.note(), None);
        ui.tick(&m, t + MS(3000));
        assert_eq!((ui.note(), ui.is_reading()), (Some(1), false));
    }

    #[test]
    fn shortcuts_find_the_notification_behind_the_workspaces() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[1, 2]);
        [1, 2].iter().for_each(|id| ui.show_note(*id, &m, t));
        ui.island_hover();
        ui.command(Command::Hold, &m, t);
        ui.tick(&m, t + MS(400));
        assert_eq!((ui.view(), ui.target_note()), (View::Workspaces, Some(2)));
        for (id, next) in [(2, Some(1)), (1, None)] {
            m.remove_note(id);
            ui.forget_note(id, &m, t + MS(500));
            assert_eq!((ui.view(), ui.target_note()), (View::Workspaces, next));
        }
        ui.command(Command::Release, &m, t + MS(600));
        ui.tick(&m, t + MS(5000));
        assert_eq!((ui.view(), ui.next_deadline()), (View::Hidden, None));
    }

    #[test]
    fn the_bar_can_be_seen_while_notifications_wait() {
        let (mut ui, t) = ui();
        let mut m = with_notes(&[]);
        m.add_note(Note { urgency: notes::Urgency::Critical, ..note(1) });
        ui.show_note(1, &m, t);
        ui.command(Command::Peek, &m, t);
        ui.tick(&m, t);
        assert_eq!(ui.view(), View::Bar);
        ui.tick(&m, t + MS(3100));
        assert_eq!(ui.note(), Some(1));
        // It goes away below a pointer at the edge.
        m.remove_note(1);
        ui.forget_note(1, &m, t + MS(4000));
        ui.edge_enter("a", false, t + MS(4010));
        ui.tick(&m, t + MS(4500));
        assert_eq!(ui.view(), View::Hidden);
    }
}
