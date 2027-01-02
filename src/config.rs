use std::{
    collections::BTreeMap,
    env, fmt, fs,
    io::ErrorKind,
    ops::Range,
    path::{Path, PathBuf},
};

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error},
};

use crate::{
    habits::{Habits, Hours, WeekStart},
    launch::in_path,
    lock::Face,
    render::{
        Palette, Rgb, Shade, Theme,
        scene::{Border, Style},
        text::SANS,
        theme::{Shine, Vibe},
    },
    state::Slide,
    tabs, typo,
};

/// Every setting with its default, to start from. They have a `#` in front, so
/// that better defaults reach those who keep the whole file.
pub const EXAMPLE: &str = include_str!("../contrib/config.toml");

const SETTINGS: &str = "config.toml";
const COLORS: &str = "colors.toml";

/// Terminals to look for if the settings name none.
const TERMINALS: [&str; 7] =
    ["kitty", "ghostty", "alacritty", "foot", "wezterm", "konsole", "xterm"];

/// The font that isle is made for.
pub const FONT: &str = "CaskaydiaCove Nerd Font Mono";

/// Settings from `~/.config/isle/config.toml`. Every key is optional.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Whether it looks like a terminal or like other apps. It decides on the
    /// shapes, and on the fonts that are not set.
    pub look: Vibe,
    /// Ready-made colours.
    pub theme: Palette,
    pub font: Option<String>,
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
    /// How something lights up while isle waits for it.
    pub shine: Option<Shine>,
    /// Animate. When off, views switch instantly.
    pub motion: bool,
    /// Width in pixels of the strip at the top edge that reveals the bar.
    pub edge_width: u32,
    /// Gap in pixels between the top of the screen and the island.
    pub top: i32,
    /// The line at the top edge while the island is away.
    pub line: bool,
    /// Ask GitHub once a day whether there is a newer version, and tell.
    pub updates: bool,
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
    /// What the clock of the lock screen looks like.
    pub lock_clock: Option<Face>,
    /// Whether a finger opens the lock screen as well. fprintd has to know it.
    pub fingerprint: bool,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    /// The workspaces, while SUPER or another modifier is held.
    Hold,
    /// The keys for volume and brightness.
    Media,
    /// Open a tab of the user.
    Own(&'static str),
}

impl Bound {
    const BUILT_IN: [(Bound, &str); 25] = [
        (Bound::Apps, "apps"),
        (Bound::Pdf, "pdf"),
        (Bound::Projects, "projects"),
        (Bound::Clipboard, "clipboard"),
        (Bound::Panel, "panel"),
        (Bound::Music, "music"),
        (Bound::Sound, "sound"),
        (Bound::Time, "time"),
        (Bound::Timer, "timer"),
        (Bound::System, "system"),
        (Bound::Load, "load"),
        (Bound::Inbox, "inbox"),
        (Bound::Peek, "peek"),
        (Bound::Open, "open"),
        (Bound::Dismiss, "dismiss"),
        (Bound::Clear, "clear"),
        (Bound::Dnd, "dnd"),
        (Bound::Mute, "mute"),
        (Bound::Mic, "mic"),
        (Bound::Keys, "keys"),
        (Bound::Lock, "lock"),
        (Bound::Restart, "restart"),
        (Bound::Urgent, "urgent"),
        (Bound::Hold, "hold"),
        (Bound::Media, "media"),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Bound::Own(name) => name,
            _ => Self::BUILT_IN.iter().find(|(b, _)| *b == self).map_or("", |(_, name)| name),
        }
    }
}

impl<'de> Deserialize<'de> for Bound {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        let built_in = Self::BUILT_IN.iter().find(|(_, known)| *known == name).map(|(b, _)| *b);
        let own = || tabs::name(&name).map(Bound::Own);
        built_in.or_else(own).ok_or_else(|| D::Error::custom("a shortcut needs a name"))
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

impl Keys {
    /// The same for a key to hold, which is a modifier. It has several names.
    fn held(&self) -> Option<Keys> {
        let Keys::One(name) = self else {
            return matches!(self, Keys::On(_)).then(|| self.clone());
        };
        let name = match name.trim().to_uppercase().as_str() {
            "SUPER" | "WIN" | "LOGO" | "META" | "MOD4" => "SUPER",
            "ALT" | "MOD1" => "ALT",
            "CTRL" | "CONTROL" => "CTRL",
            _ => return None,
        };
        Some(Keys::One(name.into()))
    }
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
            look: Vibe::default(),
            theme: Palette::default(),
            font: None,
            icon_font: "CaskaydiaCove Nerd Font".into(),
            font_size: 15.0,
            radius: 14.0,
            style: Style::Island,
            border: None,
            shine: None,
            motion: true,
            edge_width: 480,
            top: 10,
            line: true,
            updates: true,
            idle: 5.0,
            tabs: Slide::ALL.into(),
            hours: Hours::default(),
            week_start: WeekStart::default(),
            players: Vec::new(),
            lock_picture: PathBuf::new(),
            lock_clock: None,
            fingerprint: false,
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

/// When isle looked for a newer version, and which one it found.
pub fn update_path() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("update")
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

/// What is in the file with the settings, apart from the lines that make no sense.
pub fn written() -> toml::Table {
    Config::lenient(SETTINGS, &fs::read_to_string(path()).unwrap_or_default()).0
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
                let (mut config, mut problems) = Config::parse(&text);
                problems.extend(config.without_programs(&text, &tabs_dir()));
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
        let (mut config, mut problems) = Config::lenient::<Config>(SETTINGS, text);
        problems.extend(config.wrong_hold(text));
        problems.sort_by_key(|p| p.line);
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
    pub fn lenient<T: DeserializeOwned + Default>(
        file: &'static str,
        text: &str,
    ) -> (T, Vec<Problem>) {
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
            let what = || plain(error.message(), setting(&lines, at));
            let (line, costs, what) = match list(&lines, at) {
                Some((part, true)) => (at, part, what()),
                Some((part, false)) => (part.start, part, "a ] is missing".to_owned()),
                None => (at, at..section(&lines, at), what()),
            };
            problems.push(Problem { file, line: line + 1, what });
            lines[costs].fill("");
        }
        (T::default(), problems)
    }

    /// What is wrong with the key to hold. Then it is the usual one.
    fn wrong_hold(&mut self, text: &str) -> Option<Problem> {
        let keys = self.keys.remove(&Bound::Hold)?;
        let Some(keys) = keys.held() else {
            let what = "hold needs \"SUPER\", \"ALT\" or \"CTRL\", or false".into();
            return Some(Problem { file: SETTINGS, line: line_of(text, "keys", "hold"), what });
        };
        self.keys.insert(Bound::Hold, keys);
        None
    }

    /// Tabs and shortcuts without a program. Such a tab is there all the same, and
    /// says so as well.
    fn without_programs(&mut self, text: &str, dir: &Path) -> Vec<Problem> {
        let programs = tabs::names(dir);
        let problem = |line, name: &str, known: Vec<&str>| {
            let trouble = tabs::find(dir, name).err()?;
            let near = typo::near(name, known).filter(|_| !programs.contains(&name));
            let what = near.map(|near| format!("{name} is unknown, maybe {near}?"));
            Some(Problem { file: SETTINGS, line, what: what.unwrap_or(trouble.what) })
        };
        let mut problems = Vec::new();
        for tab in &self.tabs {
            if let Slide::Own(name) = tab {
                let known = Slide::ALL.map(Slide::name).into();
                problems.extend(problem(line_of(text, "", "tabs"), name, known));
            }
        }
        for bound in self.keys.keys() {
            if let Bound::Own(name) = bound {
                let known = Bound::BUILT_IN.map(|(_, name)| name).into();
                problems.extend(problem(line_of(text, "keys", name), name, known));
            }
        }
        // The others work as soon as there is a program.
        let known = Bound::BUILT_IN.map(|(_, name)| name);
        let typo = |name: &&str| !programs.contains(name) && typo::near(name, known).is_some();
        self.keys.retain(|bound, _| !matches!(bound, Bound::Own(name) if typo(name)));
        problems
    }

    /// A frame suits a square box, as in a terminal. Round corners look better
    /// without a line.
    pub fn border(&self) -> Border {
        let fitting = if self.radius < 6.0 { Border::Frame } else { Border::None };
        self.border.unwrap_or(fitting)
    }

    pub fn font(&self) -> &str {
        let fitting = match self.look {
            Vibe::Terminal => FONT,
            Vibe::Clean => SANS,
        };
        self.font.as_deref().unwrap_or(fitting)
    }

    /// The clock of the lock screen.
    pub fn lock_clock(&self) -> Face {
        let fitting = match self.look {
            Vibe::Terminal => Face::Dots,
            Vibe::Clean => Face::Clean,
        };
        self.lock_clock.unwrap_or(fitting)
    }

    pub fn shine(&self) -> Shine {
        let fitting = match self.look {
            Vibe::Terminal => Shine::Letters,
            Vibe::Clean => Shine::Smooth,
        };
        self.shine.unwrap_or(fitting)
    }

    pub fn habits(&self) -> Habits {
        Habits { hours: self.hours, week: self.week_start }
    }

    /// With paths written out and numbers in a range that can work.
    pub fn checked(mut self) -> Config {
        self.colors = self.theme.colors();
        self.colors.round = self.look == Vibe::Clean;
        self.colors.shine = self.shine();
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

/// Where a setting is, counted from 1, or 0 if it is written in some other way.
fn line_of(text: &str, section: &str, name: &str) -> usize {
    let mut above = "";
    for (at, line) in text.lines().enumerate() {
        if let Some(header) = line.trim_start().strip_prefix('[') {
            above = header.split(']').next().unwrap_or_default().trim();
        } else if above == section && key(line).is_some_and(|k| k.split('.').next() == Some(name)) {
            return at + 1;
        }
    }
    0
}

/// The list over several lines that this one is in, up to where it is fine again,
/// and whether the list ends there.
fn list(lines: &[&str], at: usize) -> Option<(Range<usize>, bool)> {
    let last = (0..=at.min(lines.len().checked_sub(1)?)).rev().find(|i| !lines[*i].is_empty())?;
    let depth = |line: &str| {
        let line = line.split('#').next().unwrap_or_default();
        line.matches('[').count() as i32 - line.matches(']').count() as i32
    };
    let fresh = |line: &str| key(line).is_some() || line.starts_with('[');
    let (mut open, mut from) = (0, 0);
    for (i, line) in lines.iter().enumerate() {
        if open > 0 && fresh(line) {
            return Some((from..i.min(last + 1), false));
        }
        if open <= 0 {
            (open, from) = (0, i);
        }
        open += depth(line);
        if i >= last && (open <= 0 || lines[from].trim_start().starts_with('[')) {
            return (from < i).then_some((from..i + 1, true));
        }
    }
    Some((from..last + 1, false))
}

/// Where the part ends that goes with a line. Without its name, the settings of
/// a section would end up in the one above it.
fn section(lines: &[&str], at: usize) -> usize {
    let header = |line: &&str| line.trim_start().starts_with('[');
    let next = || lines[at + 1..].iter().position(header).map_or(lines.len(), |n| at + 1 + n);
    if lines.get(at).is_some_and(header) { next() } else { (at + 1).min(lines.len()) }
}

/// The name of the setting on a line, with or without quotes.
pub fn key(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let (key, rest) = match line.chars().next()? {
        quote @ ('"' | '\'') => line[1..].split_once(quote)?,
        _ => line.split_at(line.find(['=', ' ', '\t'])?),
    };
    let is_key = rest.trim_start().starts_with('=') && !key.is_empty() && !key.starts_with('#');
    is_key.then_some(key)
}

/// The setting or the section that a line is about. In a list it is further up.
fn setting<'a>(lines: &[&'a str], at: usize) -> &'a str {
    let header = |line: &'a str| line.trim_start().strip_prefix('[')?.split(']').next();
    let above = lines.iter().take(at + 1).rev();
    above.copied().find_map(|line| key(line).or_else(|| header(line))).unwrap_or("this")
}

/// What the parser has to say about a setting, for someone who does not know it.
fn plain(message: &str, setting: &str) -> String {
    let named: Vec<&str> = message.split('`').skip(1).step_by(2).collect();
    if let (Some((name, known)), true) = (named.split_first(), message.starts_with("unknown ")) {
        return match typo::near(name, known.iter().copied()) {
            Some(near) => format!("{name} is unknown, maybe {near}?"),
            None if known.len() > 6 => format!("{name} is unknown"),
            None if message.starts_with("unknown variant") => {
                let (last, others) = known.split_last().unwrap_or((&"", &[]));
                format!("{setting} needs {} or {last}", others.join(", "))
            }
            None => format!("{name} is not {}", known.join(", ")),
        };
    }
    let expected = message.rsplit_once("expected ").map_or("", |(_, what)| what);
    let needs = match expected {
        "f32" => "a number",
        "u32" | "i32" if message.starts_with("invalid value") => {
            return format!("{setting} is out of range");
        }
        "u32" | "i32" | "i64" => "a whole number",
        "a boolean" | "`true`" | "`false`" => "true or false",
        "a sequence" => "a list, as in [\"a\", \"b\"]",
        "a string" | "path string" => "text in quotes, as in \"a\"",
        "a map" | "struct Open" => return format!("{setting} is a section, as in [{setting}]"),
        // Nobody knows what it was meant to be.
        "literal string" | "`nan`" => return "text needs quotes, as in \"a\"".into(),
        "newline, `#`" => return "there is too much on this line".into(),
        "`\"`" | "`'`" => return "a quote is missing at the end".into(),
        "`=`" => return "a = is missing".into(),
        _ if message.contains("any variant") => "keys, as in \"SUPER + R\", or false",
        _ if message.contains("string or table") => "text in quotes, as in \"a\"",
        _ if message == "duplicate key" => return format!("{setting} is there twice"),
        // These are our own words.
        _ if message.starts_with("needs ") => return format!("{setting} {message}"),
        _ => match message.strip_prefix("expected ").and_then(|m| m.split_once(", got ")) {
            Some((what, got)) => return format!("{setting} needs {what}, not {got}"),
            None => return message.lines().next().unwrap_or_default().into(),
        },
    };
    format!("{setting} needs {needs}")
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
            ("tabs = \"time\"", "tabs needs a list, as in [\"a\", \"b\"]"),
        ] {
            let (config, problems) = Config::parse(text);
            assert_eq!((config.tabs, problems.len()), (Slide::ALL.into(), 1), "{text}");
            assert_eq!(problems[0].what, what);
        }
    }

    #[test]
    fn says_which_tabs_are_missing() {
        let text = "top = 4\n tabs = [\"tiem\", \"time\", \"weather\"]";
        let problems = parse(text).without_programs(text, Path::new("/no/such/folder"));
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
        assert_eq!(
            (c.lock_clock(), parse("lock_clock = 'font'").lock_clock()),
            (Face::Dots, Face::Font)
        );
        let clean = parse("look = 'clean'");
        assert_eq!((clean.font(), clean.lock_clock()), (SANS, Face::Clean));
        assert!(clean.colors.round && !c.colors.round);
        assert_eq!([&c, &clean].map(|c| c.colors.shine), [Shine::Letters, Shine::Smooth]);
        assert_eq!(parse("shine = 'smooth'").colors.shine, Shine::Smooth);
        let own = parse("look = 'clean'\nfont = 'Geist'\nlock_clock = 'dots'");
        assert_eq!((own.font(), own.lock_clock()), ("Geist", Face::Dots));
        let (_, problems) = Config::parse("lock_clock = 'round'");
        assert_eq!(problems[0].what, "lock_clock needs dots, font, clean or blocks");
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
                "3: font_size needs a number",
                "5: there is too much on this line",
                "6: text needs quotes, as in \"a\"",
                "7: a quote is missing at the end",
                "9: border needs frame, edge, hairline or none",
                "10: radius is there twice",
                "11: colours is unknown, maybe colors?",
                "16: base needs #rrggbb, not \"black\"",
            ]
        );
    }

    #[test]
    fn a_mistake_names_the_setting() {
        for (text, what) in [
            ("top = 1.5", "top needs a whole number"),
            ("edge_width = -1", "edge_width is out of range"),
            ("motion = 1", "motion needs true or false"),
            ("motion = True", "motion needs true or false"),
            ("hours = 13", "hours needs 12 or 24"),
            ("font = 3", "font needs text in quotes, as in \"a\""),
            ("theme = 3", "theme needs text in quotes, as in \"a\""),
            ("open = 3", "open is a section, as in [open]"),
            ("[tabs]", "tabs needs a list, as in [\"a\", \"b\"]"),
            ("[open]\n[open]", "open is there twice"),
            ("[commands]\n'my = backup' = 3", "my = backup needs text in quotes, as in \"a\""),
            ("radius 3", "a = is missing"),
            // It is above the line with the mistake.
            (
                "timer_presets = [\n5, # one = 1\n#two = 2\n'x',\n]",
                "timer_presets needs a whole number",
            ),
            ("pdf_dirs = [\n'a', 'b=c',\n3]", "pdf_dirs needs text in quotes, as in \"a\""),
        ] {
            let (_, problems) = Config::parse(text);
            assert_eq!(problems.len(), 1, "{text}");
            assert_eq!(problems[0].what, what);
        }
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
        assert_eq!(c.colors.base, Palette::TokyoNight.colors().base);
        assert_ne!(c.colors.base, Theme::default().base);
        let light = parse("theme = 'nord-light'").colors;
        assert_eq!(light.base, Palette::NordLight.colors().base);
        // Its name in the first versions.
        assert_eq!(parse("theme = 'isle'").colors, Theme::default());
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
        assert_eq!(c.colors.red, Palette::Nord.colors().red);
        assert_eq!(c.colors.faint, Rgb(51, 51, 51), "a little of the text");
        let said: Vec<String> = problems.iter().map(Problem::to_string).collect();
        assert_eq!(
            said,
            [
                "colors.toml, line 4: black is unknown",
                "colors.toml, line 5: dim needs #rrggbb, not \"grey\"",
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
        let (c, problems) = Config::parse("[keys]\napps = 3\npdf = false");
        assert_eq!(bindings(&c.keys), "pdf\n");
        assert_eq!(problems[0].what, "apps needs keys, as in \"SUPER + R\", or false");
        // All of them are there for the keys as well.
        let lua = include_str!("../contrib/hyprland.lua");
        for (_, name) in Bound::BUILT_IN {
            assert!(lua.contains(name), "{name}");
        }
    }

    #[test]
    fn tabs_of_the_user_have_shortcuts_too() {
        let dir = env::temp_dir().join(format!("isle-keys-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::copy("/bin/true", dir.join("weather.10m.sh")).unwrap();
        fs::write(dir.join("loads"), "").unwrap();
        let text = "tabs = ['weather']\n[commands]\ncrypto = 'x'\n[keys]\n\"weather.10m.sh\" = 'F1'\n\
                    crypto = 'F2'\nloads = 'F3'\nrestrat = 'F4'\ntimer = 'F5'";
        let mut c = parse(text);
        let problems = c.without_programs(text, &dir);
        // One that is not there yet, or may not run, may later.
        assert_eq!(bindings(&c.keys), "timer\tF5\ncrypto\tF2\nloads\tF3\nweather\tF1\n");
        let mut said: Vec<String> = problems.iter().map(ToString::to_string).collect();
        said.sort();
        assert_eq!(
            said,
            [
                "config.toml, line 6: there is no crypto yet",
                "config.toml, line 7: loads may not run",
                "config.toml, line 8: restrat is unknown, maybe restart?",
            ]
        );
        let (_, problems) = Config::parse("[keys]\n'a/b' = 'F1'");
        assert_eq!(problems[0].what, "a shortcut needs a name");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn another_key_can_show_the_workspaces() {
        let held = |value: &str| {
            let (c, problems) = Config::parse(&format!("[keys]\nhold = {value}"));
            (bindings(&c.keys), problems)
        };
        for (value, line) in [
            ("true", ""),
            ("false", "hold\n"),
            ("'super'", "hold\tSUPER\n"),
            ("'Alt'", "hold\tALT\n"),
            ("'control'", "hold\tCTRL\n"),
        ] {
            assert_eq!(held(value), (line.into(), vec![]), "{value}");
        }
        let what = "hold needs \"SUPER\", \"ALT\" or \"CTRL\", or false";
        for wrong in ["'SHIFT'", "'SUPER + ALT'", "['ALT']"] {
            let problem = Problem { file: SETTINGS, line: 2, what: what.into() };
            assert_eq!(held(wrong), (String::new(), vec![problem]), "{wrong}");
        }
    }
}
