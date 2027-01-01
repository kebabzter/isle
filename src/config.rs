use std::{
    collections::BTreeMap,
    env, fmt, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error},
};

use crate::{
    habits::{Habits, Hours, WeekStart},
    launch::in_path,
    render::{
        Mode, Palette, Rgb, Shade, Theme,
        scene::{Border, Style},
    },
    state::Slide,
    tabs,
};

/// Every setting with its default, to start from. They have a `#` in front, so
/// that better defaults reach those who keep the whole file.
pub const EXAMPLE: &str = include_str!("../contrib/config.toml");

const SETTINGS: &str = "config.toml";
const COLORS: &str = "colors.toml";

/// Terminals to look for if the settings name none.
const TERMINALS: [&str; 7] =
    ["kitty", "ghostty", "alacritty", "foot", "wezterm", "konsole", "xterm"];

/// Settings from `~/.config/isle/config.toml`. Every key is optional.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Ready-made colours.
    pub theme: Palette,
    /// Dark or light ones.
    pub mode: Mode,
    pub font: String,
    /// Font for icons that programs put into titles. Those of isle itself are
    /// built in. The non-Mono variant draws them at a readable size.
    pub icon_font: String,
    pub font_size: f32,
    /// Corner radius of the frame. 0 is square.
    pub radius: f32,
    /// Whether the island floats or hangs from the edge of the screen.
    pub style: Style,
    /// Outline of the box. By default it goes with the corners.
    pub border: Option<Border>,
    /// Animate. When off, views switch instantly.
    pub motion: bool,
    /// Width in pixels of the strip at the top edge that reveals the bar.
    pub edge_width: u32,
    /// Gap in pixels between the top of the screen and the island.
    pub top: i32,
    /// Close the island after this many seconds without a key or the pointer. 0
    /// leaves it open.
    pub idle: f32,
    /// The tabs of the panel, in this order. Empty for all that are built in.
    pub tabs: Vec<Slide>,
    /// Whether the clock goes up to 12 or to 24.
    pub hours: Hours,
    /// The day that the weeks of the calendar start on.
    pub week_start: WeekStart,
    /// Media players to show, by MPRIS name. The first one that plays wins.
    /// Empty for all there are.
    pub players: Vec<String>,
    /// Picture behind the lock screen, which blurs it. Empty for the wallpaper
    /// that hyprpaper shows.
    pub lock_picture: PathBuf,
    /// Empty for `$TERMINAL`, or else the first one that is installed.
    pub terminal: String,
    /// Empty for `$EDITOR`, or else the first one that is installed.
    pub editor: String,
    pub pdf_viewer: String,
    pub pdf_dirs: Vec<PathBuf>,
    /// Folders with projects, or with folders of projects.
    pub project_dirs: Vec<PathBuf>,
    /// A script that runs the timer in the background. Empty for the built-in
    /// one.
    pub timer: PathBuf,
    /// How long a new timer runs, unless changed on the slide.
    pub timer_minutes: u32,
    /// Lengths to choose from on the slide, in minutes.
    pub timer_presets: Vec<u32>,
    pub open: Open,
    /// Lines for the shell to have in the launcher, by name.
    pub commands: BTreeMap<String, String>,
    /// Shortcuts of Hyprland, which `contrib/hyprland.lua` asks for.
    pub keys: BTreeMap<Bound, Keys>,
    /// Colours in place of those from the theme.
    #[serde(rename = "colors")]
    pub own_colors: BTreeMap<Shade, Rgb>,
    #[serde(skip)]
    pub colors: Theme,
    #[serde(skip)]
    pub home: PathBuf,
}

/// What a shortcut can do.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Bound {
    Apps,
    Pdf,
    Projects,
    Clipboard,
    Panel,
    Music,
    Sound,
    Time,
    Timer,
    System,
    Load,
    Inbox,
    Peek,
    Open,
    Dismiss,
    Clear,
    Dnd,
    Mute,
    Mic,
    Keys,
    Lock,
    Restart,
    /// To the window that wants attention.
    Urgent,
    /// The workspaces, while SUPER is held.
    Hold,
    /// The keys for volume and brightness.
    Media,
}

impl Bound {
    pub fn name(self) -> &'static str {
        match self {
            Bound::Apps => "apps",
            Bound::Pdf => "pdf",
            Bound::Projects => "projects",
            Bound::Clipboard => "clipboard",
            Bound::Panel => "panel",
            Bound::Music => "music",
            Bound::Sound => "sound",
            Bound::Time => "time",
            Bound::Timer => "timer",
            Bound::System => "system",
            Bound::Load => "load",
            Bound::Inbox => "inbox",
            Bound::Peek => "peek",
            Bound::Open => "open",
            Bound::Dismiss => "dismiss",
            Bound::Clear => "clear",
            Bound::Dnd => "dnd",
            Bound::Mute => "mute",
            Bound::Mic => "mic",
            Bound::Keys => "keys",
            Bound::Lock => "lock",
            Bound::Restart => "restart",
            Bound::Urgent => "urgent",
            Bound::Hold => "hold",
            Bound::Media => "media",
        }
    }
}

/// The keys for something. `false` is none, `true` those it has anyway.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Keys {
    On(bool),
    One(String),
    Several(Vec<String>),
}

/// Command lines of the full tools behind the slides. Empty for none. Those that
/// begin with `terminal` run in the one from the settings.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Open {
    /// The player on show goes first if this is one of them, or empty.
    pub music: String,
    pub sound: String,
    pub time: String,
    pub system: String,
    pub load: String,
}

impl Default for Open {
    fn default() -> Self {
        Open {
            music: String::new(),
            sound: "pavucontrol".into(),
            time: "gnome-calendar".into(),
            system: "terminal nmtui".into(),
            load: "terminal htop".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: Palette::default(),
            mode: Mode::default(),
            font: "CaskaydiaCove Nerd Font Mono".into(),
            icon_font: "CaskaydiaCove Nerd Font".into(),
            font_size: 15.0,
            radius: 14.0,
            style: Style::Island,
            border: None,
            motion: true,
            edge_width: 480,
            top: 10,
            idle: 5.0,
            tabs: Slide::ALL.into(),
            hours: Hours::default(),
            week_start: WeekStart::default(),
            players: Vec::new(),
            lock_picture: PathBuf::new(),
            terminal: String::new(),
            editor: String::new(),
            pdf_viewer: "xdg-open".into(),
            pdf_dirs: ["~/Documents", "~/Downloads"].map(Into::into).into(),
            project_dirs: ["~/dev", "~/projects", "~/code", "~/src"].map(Into::into).into(),
            timer: PathBuf::new(),
            timer_minutes: 25,
            timer_presets: vec![5, 15, 25, 45, 60],
            open: Open::default(),
            commands: BTreeMap::new(),
            keys: BTreeMap::new(),
            own_colors: BTreeMap::new(),
            colors: Theme::default(),
            home: env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from),
        }
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match env::var_os(var).map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback),
    }
    .join("isle")
}

/// Where people put the programs for tabs of their own.
pub fn tabs_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("tabs")
}

/// Do Not Disturb is on while this file is there.
pub fn dnd_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("dnd")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

pub fn history_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("history.json")
}

/// This file is there once isle has introduced itself.
pub fn welcomed_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("welcomed")
}

/// When and where isle crashed.
pub fn crashes_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("crashes")
}

/// The file with the settings.
pub fn path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join(SETTINGS)
}

/// Colours that a program makes, such as pywal or matugen.
pub fn colors_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join(COLORS)
}

/// A line of the settings that makes no sense, and was left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    file: &'static str,
    /// Counted from 1, or 0 for all of it.
    line: usize,
    what: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.line {
            0 => write!(f, "{}: {}", self.file, self.what),
            line => write!(f, "{}, line {line}: {}", self.file, self.what),
        }
    }
}

impl Config {
    /// The settings, and what was wrong with them.
    pub fn load() -> (Config, Vec<Problem>) {
        let unread = |file, e| Problem { file, line: 0, what: format!("cannot read it: {e}") };
        let (config, mut problems) = match fs::read_to_string(path()) {
            Ok(text) => {
                let (config, mut problems) = Config::parse(&text);
                problems.extend(missing_tabs(&text, &config.tabs, &tabs_dir()));
                problems.sort_by_key(|p| p.line);
                (config, problems)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Config::parse(""),
            Err(e) => (Config::default().checked(), vec![unread(SETTINGS, e)]),
        };
        match fs::read_to_string(colors_path()) {
            Ok(text) => {
                let (config, more) = config.with_colors(&text);
                problems.extend(more);
                return (config, problems);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => problems.push(unread(COLORS, e)),
        }
        (config, problems)
    }

    pub fn parse(text: &str) -> (Config, Vec<Problem>) {
        let (config, problems) = Config::lenient::<Config>(SETTINGS, text);
        (config.checked(), problems)
    }

    /// With the colours from a program. Those in the settings go over them.
    fn with_colors(mut self, text: &str) -> (Config, Vec<Problem>) {
        let (mut colors, problems) = Config::lenient::<BTreeMap<Shade, Rgb>>(COLORS, text);
        let found = |shade| colors.get(&shade).copied();
        if let (Some(base), Some(ink), None) =
            (found(Shade::Base), found(Shade::Text), found(Shade::Faint))
        {
            // pywal has nothing between the background and the text.
            colors.insert(Shade::Faint, base.mix(ink, 0.2));
        }
        colors.extend(self.own_colors);
        self.own_colors = colors;
        (self.checked(), problems)
    }

    /// A mistake costs the line it is on, and the others still count.
    fn lenient<T: DeserializeOwned + Default>(file: &'static str, text: &str) -> (T, Vec<Problem>) {
        /// With this many, it is no file with settings.
        const MOST: usize = 50;
        let mut lines: Vec<&str> = text.lines().collect();
        let mut problems = Vec::new();
        while problems.len() < MOST {
            let text = lines.join("\n");
            let error = match toml::from_str(&text) {
                Ok(read) => {
                    problems.sort_by_key(|p: &Problem| p.line);
                    return (read, problems);
                }
                Err(error) => error,
            };
            let at = error.span().map_or(0, |s| s.start.min(text.len()));
            let at = text.as_bytes()[..at].iter().filter(|b| **b == b'\n').count();
            let (from, to, what) = match unclosed(&lines, at) {
                Some((from, to)) => (from, to, "a ] is missing".to_owned()),
                None => (at, section(&lines, at), plain(error.message())),
            };
            problems.push(Problem { file, line: from + 1, what });
            lines[from..to].fill("");
        }
        (T::default(), problems)
    }

    /// A frame suits a square box, as in a terminal. Round corners look better
    /// without a line.
    pub fn border(&self) -> Border {
        let fitting = if self.radius < 6.0 { Border::Frame } else { Border::None };
        self.border.unwrap_or(fitting)
    }

    pub fn habits(&self) -> Habits {
        Habits { hours: self.hours, week: self.week_start }
    }

    /// With paths written out and numbers in a range that can work.
    pub fn checked(mut self) -> Config {
        self.colors = self.theme.colors(self.mode);
        for (shade, color) in &self.own_colors {
            self.colors.set(*shade, *color);
        }
        self.radius = self.radius.clamp(0.0, 40.0);
        self.font_size = self.font_size.clamp(8.0, 40.0);
        self.edge_width = self.edge_width.clamp(16, 4000);
        self.top = if self.style == Style::Notch { 0 } else { self.top.clamp(0, 200) };
        let mut known = Vec::new();
        self.tabs.retain(|tab| {
            !known.contains(tab) && {
                known.push(*tab);
                true
            }
        });
        // There is only room for so many dots.
        self.tabs.truncate(16);
        if self.tabs.is_empty() {
            self.tabs = Slide::ALL.into();
        }
        // Nobody can do anything with it in less than a second.
        self.idle = if self.idle > 0.0 { self.idle.clamp(1.0, 3600.0) } else { 0.0 };
        self.timer_minutes = self.timer_minutes.clamp(1, 24 * 60 - 1);
        self.timer_presets.retain(|m| (1..24 * 60).contains(m));
        self.timer_presets.sort_unstable();
        self.timer_presets.dedup();
        if self.terminal.trim().is_empty() {
            let wanted = env::var("TERMINAL").ok().filter(|t| !t.is_empty() && in_path(t));
            let found = || TERMINALS.into_iter().find(|t| in_path(t)).unwrap_or("xterm").into();
            self.terminal = wanted.unwrap_or_else(found);
        }
        let paths = self.pdf_dirs.iter_mut().chain(&mut self.project_dirs);
        for path in paths.chain([&mut self.timer, &mut self.lock_picture]) {
            if let Ok(rest) = path.strip_prefix("~") {
                *path = self.home.join(rest);
            }
        }
        self
    }
}

impl<'de> Deserialize<'de> for Slide {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        let own = || tabs::name(&name).map(Slide::Own);
        Slide::parse(name.trim()).or_else(own).ok_or_else(|| D::Error::custom("a tab needs a name"))
    }
}

/// Tabs without a program. They are there all the same, and say so as well.
fn missing_tabs(text: &str, tabs: &[Slide], dir: &Path) -> Vec<Problem> {
    let named = |l: &str| l.split_once('=').is_some_and(|(key, _)| key.trim() == "tabs");
    let line = text.lines().position(named).map_or(0, |at| at + 1);
    let problem = |tab: &Slide| {
        let Slide::Own(name) = tab else { return None };
        let trouble = tabs::find(dir, name).err()?;
        let near = Slide::ALL.iter().map(|s| (distance(name, s.name()), s.name())).min();
        let what = match near {
            Some((0..=2, near)) => format!("{name} is unknown, maybe {near}?"),
            _ => trouble.what,
        };
        Some(Problem { file: SETTINGS, line, what })
    };
    tabs.iter().filter_map(problem).collect()
}

/// Where a list starts that is still open on a line, and the line after it that
/// is fine again.
fn unclosed(lines: &[&str], at: usize) -> Option<(usize, usize)> {
    let last = (0..=at.min(lines.len().checked_sub(1)?)).rev().find(|i| !lines[*i].is_empty())?;
    let depth = |line: &str| {
        let line = line.split('#').next().unwrap_or_default();
        line.matches('[').count() as i32 - line.matches(']').count() as i32
    };
    let (mut open, mut from) = (0, 0);
    for (i, line) in lines[..=last].iter().enumerate() {
        let fresh = line.split_once('=').is_some_and(|(key, _)| !key.contains(['"', '\'', '[']));
        if open > 0 && (fresh || line.starts_with('[')) {
            return Some((from, i));
        }
        if open <= 0 {
            (open, from) = (0, i);
        }
        open += depth(line);
    }
    let table = lines[from].trim_start().starts_with('[');
    (open > 0 && !table).then_some((from, last + 1))
}

/// Where the part ends that goes with a line. Without its name, the settings of
/// a section would end up in the one above it.
fn section(lines: &[&str], at: usize) -> usize {
    let header = |line: &&str| line.trim_start().starts_with('[');
    let next = || lines[at + 1..].iter().position(header).map_or(lines.len(), |n| at + 1 + n);
    if lines.get(at).is_some_and(header) { next() } else { (at + 1).min(lines.len()) }
}

/// What the parser has to say, for someone who does not know it.
fn plain(message: &str) -> String {
    let named: Vec<&str> = message.split('`').skip(1).step_by(2).collect();
    if let (Some((name, known)), true) = (named.split_first(), message.starts_with("unknown ")) {
        let near = known.iter().map(|k| (distance(name, k), *k)).min();
        let near = near.filter(|(d, k)| *d <= 2 || (*d <= 4 && k.starts_with(name)));
        return match near {
            Some((_, near)) => format!("{name} is unknown, maybe {near}?"),
            None if known.len() <= 6 => format!("{name} is not {}", known.join(", ")),
            None => format!("{name} is unknown"),
        };
    }
    let expected = message.rsplit_once("expected ").map_or("", |(_, what)| what);
    match expected {
        "f32" => "needs a number".into(),
        "u32" | "i32" => "needs a whole number".into(),
        "a boolean" => "needs true or false".into(),
        "a sequence" => "needs a list, as in [\"a\", \"b\"]".into(),
        "a string" | "path string" | "literal string" | "`nan`" => {
            "text needs quotes, as in \"a\"".into()
        }
        "newline, `#`" => "there is too much on this line".into(),
        "`\"`" | "`'`" => "a quote is missing at the end".into(),
        _ if message.contains("any variant") => "needs keys, as in \"SUPER + R\", or false".into(),
        _ if message == "duplicate key" => "is there twice".into(),
        _ => message.lines().next().unwrap_or_default().into(),
    }
}

/// How many letters to change, add or take away to get from one to the other.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.chars().count()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.chars().enumerate() {
            let swap = corner + (x != y) as usize;
            corner = row[j + 1];
            row[j + 1] = swap.min(corner + 1).min(row[j] + 1);
        }
    }
    row.last().copied().unwrap_or(0)
}

/// The example with everything in it turned on.
fn all_on() -> String {
    let setting = |l: &str| l.starts_with(|c: char| c.is_ascii_lowercase());
    let on = |l: &str| l.strip_prefix('#').filter(|l| setting(l)).unwrap_or(l).to_owned();
    EXAMPLE.lines().map(on).collect::<Vec<_>>().join("\n")
}

/// The keys that isle takes if the settings say nothing else.
pub fn default_keys() -> BTreeMap<Bound, Keys> {
    Config::parse(&all_on()).0.keys
}

/// Keys from the settings, for `contrib/hyprland.lua`: a command on each line,
/// then its keys after tabs. Without any, it is to have none.
pub fn bindings(keys: &BTreeMap<Bound, Keys>) -> String {
    let mut lines = String::new();
    for (bound, keys) in keys {
        let keys = match keys {
            Keys::On(true) => continue,
            Keys::On(false) => &[][..],
            Keys::One(key) => std::slice::from_ref(key),
            Keys::Several(keys) => keys,
        };
        lines += bound.name();
        for key in keys.iter().filter(|k| !k.trim().is_empty()) {
            lines += &format!("\t{}", key.replace(char::is_control, " ").trim());
        }
        lines.push('\n');
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Rgb;

    fn parse(text: &str) -> Config {
        let (config, problems) = Config::parse(text);
        assert_eq!(problems, [], "{text}");
        config
    }

    #[test]
    fn tabs_are_built_in_or_programs() {
        let tabs = |text: &str| parse(text).tabs;
        assert_eq!(tabs(""), Slide::ALL);
        assert_eq!(tabs("tabs = []"), Slide::ALL);
        let own = Slide::Own("weather");
        let text = r#"tabs = ["inbox", "weather.10m.sh", "time", "weather", "inbox"]"#;
        assert_eq!(tabs(text), [Slide::Inbox, own, Slide::Time]);
        for (text, what) in [
            ("tabs = [\"../x\"]", "a tab needs a name"),
            ("tabs = \"time\"", "needs a list, as in [\"a\", \"b\"]"),
        ] {
            let (config, problems) = Config::parse(text);
            assert_eq!((config.tabs, problems.len()), (Slide::ALL.into(), 1), "{text}");
            assert_eq!(problems[0].what, what);
        }
    }

    #[test]
    fn says_which_tabs_are_missing() {
        let text = "top = 4\n tabs = [\"tiem\", \"time\", \"weather\"]";
        let problems = missing_tabs(text, &parse(text).tabs, Path::new("/no/such/folder"));
        let said: Vec<String> = problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            said,
            [
                "config.toml, line 2: tiem is unknown, maybe time?",
                "config.toml, line 2: there is no weather yet"
            ]
        );
    }

    #[test]
    fn missing_keys_use_defaults() {
        let c = parse(
            "motion = false\npdf_dirs = ['~/x', '/y']\n[colors]\nbase = '#000000'\n[open]\nsound = 'pulsemixer'",
        );
        assert!(!c.motion);
        assert_eq!(c.pdf_dirs, [c.home.join("x"), PathBuf::from("/y")]);
        assert_eq!(c.colors.base, Rgb(0, 0, 0));
        assert_eq!(c.colors.bright, Theme::default().bright);
        assert!(!c.terminal.is_empty());
        assert_eq!((c.open.sound.as_str(), c.open.load.as_str()), ("pulsemixer", "terminal htop"));
        assert_eq!(c.timer, PathBuf::new());
        assert_eq!(parse("timer = '~/t'").timer, c.home.join("t"));
        assert_eq!(c.border(), Border::None);
        assert_eq!(parse("radius = 0").border(), Border::Frame);
        assert_eq!(parse("border = 'edge'").border(), Border::Edge);
        let notch = parse("style = 'notch'\ntop = 20");
        assert_eq!((notch.style, notch.top), (Style::Notch, 0), "it hangs from the edge");
    }

    #[test]
    fn the_example_shows_every_default() {
        // Nothing counts until someone takes the `#` away.
        let defaults = format!("{:?}", Config::default().checked());
        assert_eq!(format!("{:?}", parse(EXAMPLE)), defaults);
        let mut all = parse(&all_on());
        assert_eq!(all.own_colors.len(), 12);
        all.own_colors.clear();
        let lua = include_str!("../contrib/hyprland.lua");
        for line in bindings(&all.keys).lines() {
            let mut words = line.split('\t');
            let name = words.next().unwrap();
            let keys: String = words.map(|key| format!(", \"{key}\"")).collect();
            let urgent = name == "urgent" && lua.contains("or { \"SUPER + U\" }");
            assert!(urgent || lua.contains(&format!("{{ \"{name}\"{keys} }}")), "{line}");
        }
        assert_eq!(all.keys.len(), 25);
        all.keys.clear();
        assert_eq!(format!("{all:?}"), defaults);
        // Nothing may be missing from it either.
        let code = include_str!("config.rs");
        let fields = code.split("#[cfg(test)]").next().unwrap().lines();
        let fields = fields.filter_map(|l| l.strip_prefix("    pub ")?.split_once(": "));
        for (name, _) in
            fields.filter(|(name, _)| !name.contains(' ') && !["home", "own_colors"].contains(name))
        {
            let shown = |l: &str| {
                let l = l.trim_start_matches(['#', ' ']);
                l.starts_with(&format!("{name} = ")) || l.starts_with(&format!("[{name}]"))
            };
            assert!(EXAMPLE.lines().any(shown), "{name}");
        }
    }

    #[test]
    fn a_mistake_costs_one_line() {
        let text = "fnot = 'x'\nradius = 3\nfont_size = 'big'\ntop = 1\nidle = 1,5\nmotion = no\n\
            terminal = \"foot\npdf_viewer = \"mupdf\"\nborder = 'round'\nradius = 4\n\
            [colours]\nbase = '#000000'\n[open]\nload = 'btop'\n[colors]\nbase = 'black'\n";
        let (c, problems) = Config::parse(text);
        assert_eq!((c.radius, c.top, c.pdf_viewer.as_str()), (3.0, 1, "mupdf"));
        assert_eq!((c.open.load.as_str(), c.commands.len()), ("btop", 0));
        let said = problems.iter().map(Problem::to_string).collect::<Vec<_>>();
        let said: Vec<&str> =
            said.iter().map(|s| s.strip_prefix("config.toml, line ").unwrap()).collect();
        assert_eq!(
            said,
            [
                "1: fnot is unknown, maybe font?",
                "3: needs a number",
                "5: there is too much on this line",
                "6: text needs quotes, as in \"a\"",
                "7: a quote is missing at the end",
                "9: round is not frame, edge, hairline, none",
                "10: is there twice",
                "11: colours is unknown, maybe colors?",
                "16: expected #rrggbb, got \"black\"",
            ]
        );
    }

    #[test]
    fn a_list_that_does_not_end_takes_nothing_else_with_it() {
        for (text, line) in [
            ("top = 1\npdf_dirs = ['a',\n  'b'\nradius = 5", 2),
            ("top = 1\nradius = 5\npdf_dirs = ['a',\n'b',", 3),
            ("top = 1\nradius = 5\npdf_dirs = ['a'\n[open]\nload = 'btop'", 3),
        ] {
            let (c, problems) = Config::parse(text);
            assert_eq!((c.top, c.radius, c.pdf_dirs.len()), (1, 5.0, 2), "{text}");
            let said: Vec<String> = problems.iter().map(Problem::to_string).collect();
            assert_eq!(said, [format!("config.toml, line {line}: a ] is missing")], "{text}");
        }
        assert_eq!(parse("pdf_dirs = [\n  'a', # one ]\n  'b=c',\n]\ntop = 2").top, 2);
        let (c, problems) = Config::parse("\u{0}garbage\n\n???");
        assert_eq!((c.top, problems.len()), (10, 2));
    }

    #[test]
    fn colours_come_from_the_theme_and_one_by_one() {
        let c = parse("theme = 'tokyo-night'\n[colors]\nplum = '#010203'");
        assert_eq!(c.colors.plum, Rgb(1, 2, 3));
        assert_eq!(c.colors.base, Palette::TokyoNight.colors(Mode::Dark).base);
        assert_ne!(c.colors.base, Theme::default().base);
        let light = parse("theme = 'nord'\nmode = 'light'").colors;
        assert_eq!(light.base, Palette::Nord.colors(Mode::Light).base);
        let (c, problems) = Config::parse("theme = 'catpuccin'");
        assert_eq!(c.colors.base, Theme::default().base);
        assert_eq!(problems[0].what, "catpuccin is unknown, maybe catppuccin?");
    }

    #[test]
    fn colours_of_a_program_go_between_the_theme_and_the_settings() {
        let text = "base = '#111111'\ntext = '#bbbbbb'\nplum = '#222222'\nblack = '#000000'\n\
            dim = 'grey'\n";
        let settings = parse("theme = 'nord'\nradius = 3\n[colors]\nplum = '#010203'");
        let (c, problems) = settings.with_colors(text);
        assert_eq!((c.radius, c.colors.base, c.colors.plum), (3.0, Rgb(17, 17, 17), Rgb(1, 2, 3)));
        assert_eq!(c.colors.red, Palette::Nord.colors(Mode::Dark).red);
        assert_eq!(c.colors.faint, Rgb(51, 51, 51), "a little of the text");
        let said: Vec<String> = problems.iter().map(Problem::to_string).collect();
        assert_eq!(
            said,
            [
                "colors.toml, line 4: black is unknown",
                "colors.toml, line 5: expected #rrggbb, got \"grey\"",
            ]
        );
        let (c, problems) = parse("").with_colors("");
        assert_eq!((c.colors.faint, problems.len()), (Theme::default().faint, 0));
    }

    #[test]
    fn the_templates_have_a_colour_for_everything() {
        for (text, known) in [
            (include_str!("../contrib/colors/matugen.toml"), ["{{colors.", ".default.hex}}"]),
            (include_str!("../contrib/colors/pywal.toml"), ["{", "}"]),
        ] {
            let mut filled = String::new();
            for line in text.lines() {
                let Some((name, value)) = line.split_once(" = ").filter(|_| !line.starts_with('#'))
                else {
                    assert!(!line.contains(['{', '}']), "it would be filled in as well: {line}");
                    continue;
                };
                let value = value.trim_matches('"');
                assert!(value.starts_with(known[0]) && value.ends_with(known[1]), "{line}");
                filled += &format!("{name} = '#0000ff'\n");
            }
            let (c, problems) = parse("").with_colors(&filled);
            assert_eq!((c.own_colors.len(), problems.len()), (12, 0), "{filled}");
        }
    }

    #[test]
    fn says_which_keys_to_bind() {
        let c = parse(
            "[keys]\napps = 'SUPER + R'\ntime = ['F9', ' SUPER + T ']\nload = false\nmedia = true",
        );
        assert_eq!(bindings(&c.keys), "apps\tSUPER + R\ntime\tF9\tSUPER + T\nload\n");
        let (c, problems) = Config::parse("[keys]\nlauncher = 'x'\napps = 3\npdf = false");
        assert_eq!(bindings(&c.keys), "pdf\n");
        assert_eq!(problems[1].what, "needs keys, as in \"SUPER + R\", or false");
        // All of them are there for the keys as well.
        let lua = include_str!("../contrib/hyprland.lua");
        for name in ["Apps", "Inbox", "Clear", "Mute", "Mic", "Urgent", "Hold", "Media"] {
            assert!(lua.contains(&name.to_lowercase()), "{name}");
        }
    }
}
