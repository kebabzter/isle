//! Connects isle with Hyprland, step by step, and takes that back.

mod edit;

use std::{
    env, fmt, fs,
    io::{BufRead, BufReader, IsTerminal, Write, stdin, stdout},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, getuid, kill_process, test_kill_process};

use crate::{
    config::{self, Bound, Config, Keys},
    ipc,
    launch::{in_path, this},
    render::text,
    settings,
    sources::hyprland::{self, Bind},
};
use edit::{Change, Comment};

/// What to load in Hyprland, for those who only have the program.
const LUA: &str = include_str!("../../contrib/hyprland.lua");
/// What `install.sh` puts into `share` next to the program.
const SHARED: [&str; 6] = [
    "isle",
    "man/man1/isle.1",
    "bash-completion/completions/isle",
    "zsh/site-functions/_isle",
    "fish/vendor_completions.d/isle.fish",
    "man/man5/isle.5",
];

pub fn run(args: &[&str]) -> Result<()> {
    let mut talk = Talk { yes: args.contains(&"--yes"), each: false };
    if args.contains(&"--undo") { undo(&mut talk) } else { set_up(&mut talk) }
}

/// Asks before anything changes: once for everything, or about each part.
struct Talk {
    yes: bool,
    each: bool,
}

#[derive(Debug, PartialEq)]
enum Answer {
    Yes,
    No,
    /// Ask about each part.
    Choose,
}

impl Answer {
    /// Enter means yes.
    fn parse(typed: &str) -> Answer {
        match typed.trim().to_lowercase().chars().next() {
            Some('n') => Answer::No,
            Some('c') => Answer::Choose,
            _ => Answer::Yes,
        }
    }
}

impl Talk {
    fn ask(&mut self, question: &str) -> Result<bool> {
        Ok(self.answer(question, "[Y/n]")? != Answer::No)
    }

    /// Ask about a part, after showing what it does, unless all of them were fine.
    fn agrees(&mut self, show: impl FnOnce(), question: &str) -> Result<bool> {
        if !self.each {
            return Ok(true);
        }
        show();
        self.ask(question)
    }

    fn answer(&mut self, question: &str, choices: &str) -> Result<Answer> {
        print!("{} {choices} ", bold(question));
        stdout().flush()?;
        if self.yes {
            println!("y");
            return Ok(Answer::Yes);
        }
        let mut answer = String::new();
        if stdin().is_terminal() {
            stdin().read_line(&mut answer)?;
        } else {
            // `curl | sh` has the script there.
            let tty = fs::File::open("/dev/tty");
            let tty = tty.ok().context("run `isle setup` in a terminal, or with --yes")?;
            BufReader::new(tty).read_line(&mut answer)?;
        }
        if answer.is_empty() {
            bail!("nobody answered, so nothing else changes");
        }
        Ok(Answer::parse(&answer))
    }
}

fn bold(text: &str) -> String {
    if stdout().is_terminal() { format!("\x1b[1m{text}\x1b[0m") } else { text.into() }
}

/// The folder with the config of Hyprland, and everything else about the system.
struct Place {
    home: PathBuf,
    hypr: PathBuf,
}

impl Place {
    fn new() -> Place {
        let home = env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
        let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let config = config.filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
        Place { hypr: config.join("hypr"), home }
    }

    fn main(&self) -> PathBuf {
        self.hypr.join("hyprland.lua")
    }

    fn hypridle(&self) -> PathBuf {
        self.hypr.join("hypridle.conf")
    }

    /// A path as people write it.
    fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }

    /// How a config calls isle.
    fn isle(&self) -> String {
        let path = this();
        if path == "/usr/bin/isle" { "isle".into() } else { self.short(Path::new(&path)) }
    }

    /// How to call it in a terminal, which may not have `~/.local/bin`.
    fn command(&self) -> String {
        if in_path("isle") { "isle".into() } else { self.isle() }
    }

    /// The copy that an older version left in the home folder. Nobody else would
    /// bring it up to date. Returns whether it was old.
    fn renew(&self) -> Result<bool> {
        let file = self.home.join(".local/share/isle/hyprland.lua");
        let old = fs::read_to_string(&file).is_ok_and(|text| text != LUA);
        if old {
            change(&file, LUA)?;
        }
        Ok(old)
    }

    /// The line that loads what isle needs from Hyprland.
    fn line(&self) -> Result<String> {
        let exe = PathBuf::from(this());
        let beside = exe.parent().and_then(Path::parent).map(|p| p.join("share/isle/hyprland.lua"));
        let file = match beside.filter(|p| p.is_file()) {
            Some(file) => file,
            None => {
                let file = self.home.join(".local/share/isle/hyprland.lua");
                write(&file, LUA)?;
                file
            }
        };
        Ok(match file.strip_prefix(&self.home) {
            Ok(rest) => format!("dofile(os.getenv(\"HOME\") .. \"/{}\")", rest.display()),
            Err(_) => format!("dofile(\"{}\")", file.display()),
        })
    }

    /// The parts of the config in Lua, the main one first.
    fn lua(&self) -> Vec<(PathBuf, String)> {
        let mut files = vec![self.main()];
        let mut dirs = vec![(self.hypr.clone(), 0)];
        while let Some((dir, depth)) = dirs.pop() {
            let mut paths: Vec<PathBuf> =
                fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if path.is_dir() && depth < 3 {
                    dirs.push((path, depth + 1));
                } else if path.extension().is_some_and(|e| e == "lua") && path != self.main() {
                    files.push(path);
                }
            }
        }
        let read = |path: PathBuf| Some((fs::read_to_string(&path).ok()?, path));
        files.into_iter().filter_map(read).map(|(text, path)| (path, text)).collect()
    }
}

/// Write a file, also through a link, as dotfiles have them.
fn write(path: &Path, text: &str) -> Result<()> {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let all = || {
        fs::create_dir_all(real.parent().unwrap_or(&real))?;
        fs::write(&real, text)
    };
    all().with_context(|| format!("cannot write {}", real.display()))
}

/// Where a file is kept as it was before the first change.
fn backup(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".before-isle");
    path.with_file_name(name)
}

/// Change a file that belongs to someone else.
fn change(path: &Path, text: &str) -> Result<()> {
    let copy = backup(path);
    if path.exists() && !copy.exists() {
        fs::copy(path, &copy).with_context(|| format!("cannot write {}", copy.display()))?;
    }
    write(path, text)
}

/// Write a file as it was. Then it needs no copy.
fn put_back(path: &Path, text: &str) -> Result<()> {
    write(path, text)?;
    let copy = backup(path);
    if fs::read_to_string(&copy).is_ok_and(|old| old == text) {
        fs::remove_file(copy)?;
    }
    Ok(())
}

fn set_up(talk: &mut Talk) -> Result<()> {
    let place = Place::new();
    let main = place.main();
    if !main.is_file() {
        if place.hypr.join("hyprland.conf").is_file() {
            bail!(
                "your Hyprland still uses hyprland.conf. isle needs the new hyprland.lua, and so \
                 does Hyprland since 0.57: https://hypr.land/news/26_lua"
            );
        }
        bail!("there is no {}. isle only works with Hyprland", place.short(&main));
    }
    let files = place.lua();
    let binds = hyprland::binds().unwrap_or_default();
    let before = hyprland::config_errors().unwrap_or_default();
    let mut writes: Vec<(PathBuf, String)> = Vec::new();

    let loaded = files.iter().any(|(_, text)| text.lines().any(edit::loads));
    let by_hand = binds.iter().any(|b| b.description == "isle apps");
    let connected = loaded || by_hand;
    let (config, _) = Config::load();
    let keys_wanted = wanted(&config);
    let clashes = if connected { Vec::new() } else { clashes(&keys_wanted, &binds) };
    let mut rivals = Rivals::find(&files);
    let mut idle = Idle::find(&place);

    let renewed = place.renew()?;
    if connected {
        println!("Hyprland knows isle already.");
    }
    if !connected || !rivals.names.is_empty() || idle != Idle::Ready {
        print!("{}", plan(&place, connected, &clashes, &rivals, &idle));
        match talk.answer("Go on?", "[Y/n, or c to choose]")? {
            Answer::Yes => {}
            Answer::Choose => talk.each = true,
            Answer::No if connected => (rivals, idle) = (Rivals::default(), Idle::Ready),
            Answer::No => bail!("nothing has changed"),
        }
    }
    if !connected {
        let line = place.line()?;
        let show = || {
            let main = place.short(&main);
            println!("\nisle needs this line at the end of {main}:\n\n    {line}\n");
        };
        if !talk.agrees(show, "Add it?")? {
            bail!("without it, nothing starts isle, and it has no keys");
        }
        keys(talk, &place, &keys_wanted, &clashes, &binds)?;
        let text = &files[0].1;
        writes.push((main.clone(), edit::append(text, &line, Comment::Lua)));
    }

    let (rivals, units) = rivals.turn_off(talk, &place, &mut writes)?;
    for (path, text) in &writes {
        change(path, text)?;
    }
    let inside = env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    if inside && (renewed || !writes.is_empty()) {
        reload(&before, &files)?;
    }
    for unit in units {
        systemctl(&["disable", "--now", unit]);
        let list = fs::read_to_string(units_path()).unwrap_or_default();
        write(&units_path(), &format!("{list}{unit}\n"))?;
    }
    let idle = lock(talk, &place, idle)?;

    if !inside {
        println!("\nReady. isle starts with Hyprland when you log in.");
        return hints();
    }
    for name in rivals {
        stop(name);
    }
    if idle {
        stop("hypridle");
        hyprland::start_program("hypridle")?;
    }
    start()?;
    if connected {
        println!("\nisle {} runs.", env!("CARGO_PKG_VERSION"));
        return hints();
    }
    // There may be other keys by now.
    let (config, _) = Config::load();
    let first = |bound| wanted(&config).into_iter().find(|(b, _)| *b == bound).map(|(_, key)| key);
    println!("\nisle runs, and starts when you log in.\n");
    let wide = place.command().len() + " setup --undo".len();
    let line = |what: &str, does: &str| println!("    {}  {does}", bold(&format!("{what:<wide$}")));
    for (bound, what) in [(Bound::Apps, "the launcher"), (Bound::Keys, "all keys")] {
        if let Some(key) = first(bound) {
            line(&key.replace("slash", "/"), what);
        }
    }
    let isle = place.command();
    line(&format!("{isle} settings"), "keys, colours and everything else");
    line(&format!("{isle} setup --undo"), "takes all of this back");
    hints()
}

/// Everything that setup is about to do, in short.
fn plan(place: &Place, connected: bool, clashes: &[Clash], rivals: &Rivals, idle: &Idle) -> String {
    let mut plan = vec!["\nisle will:\n".to_owned()];
    if !connected {
        let main = place.short(&place.main());
        plan.push(format!("  - start with Hyprland, by a line at the end of {main}"));
    }
    if !clashes.is_empty() {
        plan.push("  - take these keys, which do something else now:".into());
        plan.extend(clashes.iter().map(|clash| format!("      {clash}")));
    }
    if !rivals.names.is_empty() {
        plan.push(format!("  - turn off {}, which would be in its way", rivals.names.join(", ")));
    }
    match idle {
        Idle::Ready => {}
        Idle::New => {
            plan.push("  - lock the screen after five minutes, and before sleep".into());
        }
        Idle::Other(..) => plan.push("  - be the lock screen that hypridle starts".into()),
    }
    plan.push(format!("\n`{} setup --undo` takes all of it back.\n\n", place.command()));
    plan.join("\n")
}

/// Have Hyprland read its config again. If isle broke it, put it back.
fn reload(before: &str, files: &[(PathBuf, String)]) -> Result<()> {
    hyprland::ask(&["reload".into()])?;
    thread::sleep(Duration::from_millis(500));
    let errors = hyprland::config_errors().unwrap_or_default();
    if errors.is_empty() || errors == before {
        return Ok(());
    }
    for (path, text) in files {
        if fs::read_to_string(path).is_ok_and(|now| now != *text) {
            put_back(path, text)?;
        }
    }
    hyprland::ask(&["reload".into()])?;
    bail!("Hyprland does not like the change, so your config is as it was:\n{errors}");
}

/// The keys that isle takes, with what people chose in the settings.
fn wanted(config: &Config) -> Vec<(Bound, String)> {
    let mut all = config::default_keys();
    for (bound, keys) in &config.keys {
        if *keys != Keys::On(true) {
            all.insert(*bound, keys.clone());
        }
    }
    let list = |(bound, keys): (Bound, Keys)| {
        let keys = match keys {
            Keys::On(_) => Vec::new(),
            Keys::One(key) => vec![key],
            Keys::Several(keys) => keys,
        };
        keys.into_iter().map(move |key| (bound, key))
    };
    all.into_iter().flat_map(list).collect()
}

/// A key as Hyprland counts it: the modifiers, and its name.
fn parsed(key: &str) -> Option<(u32, String)> {
    let mut parts: Vec<&str> = key.split('+').map(str::trim).collect();
    let name = parts.pop()?.to_lowercase();
    let mods = parts.iter().map(|m| match m.to_uppercase().as_str() {
        "SHIFT" => 1,
        "CTRL" | "CONTROL" => 4,
        "ALT" => 8,
        "SUPER" | "WIN" | "LOGO" | "MOD4" => 64,
        _ => 0,
    });
    Some((mods.sum(), name))
}

/// What a key does now, if it is not for isle.
fn taken<'a>(key: &str, binds: &'a [Bind]) -> Option<&'a Bind> {
    let (mods, name) = parsed(key)?;
    binds.iter().find(|b| {
        b.modmask == mods && b.key.to_lowercase() == name && !b.description.starts_with("isle ")
    })
}

/// A key that isle wants and something else has.
struct Clash<'a> {
    bound: Bound,
    key: &'a str,
    bind: &'a Bind,
}

impl fmt::Display for Clash<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Clash { bound, key, bind } = self;
        let kind = bind.dispatcher.split_once('(').map_or("", |(_, k)| k.trim_end_matches(')'));
        let now = match (bind.description.as_str(), kind) {
            ("", "exec_cmd") => "a program".to_owned(),
            ("", "") => "something".to_owned(),
            ("", kind) => kind.replace(['.', '_'], " "),
            (text, _) => text.to_owned(),
        };
        write!(f, "{key:<20} now: {now:<18} isle: {}", bound.name())
    }
}

fn clashes<'a>(wanted: &'a [(Bound, String)], binds: &'a [Bind]) -> Vec<Clash<'a>> {
    let clash = |(bound, key): &'a (Bound, String)| {
        Some(Clash { bound: *bound, key, bind: taken(key, binds)? })
    };
    wanted.iter().filter_map(clash).collect()
}

/// Take the keys that do something else so far, or leave them alone.
fn keys(
    talk: &mut Talk,
    place: &Place,
    wanted: &[(Bound, String)],
    clashes: &[Clash],
    binds: &[Bind],
) -> Result<()> {
    let show = || {
        println!("\nYou use these keys for something else:\n");
        for clash in clashes {
            println!("    {clash}");
        }
        println!();
    };
    if clashes.is_empty() || talk.agrees(show, "Give them to isle?")? {
        return Ok(());
    }
    let file = config::path();
    settings::create(&file)?;
    let mut text = fs::read_to_string(&file)?;
    for bound in clashes.iter().map(|clash| clash.bound) {
        let free = |(b, key): &&(Bound, String)| *b == bound && taken(key, binds).is_none();
        let free: Vec<String> =
            wanted.iter().filter(free).map(|(_, key)| format!("{key:?}")).collect();
        let value = match &free[..] {
            [] => "false".to_owned(),
            [key] => key.clone(),
            keys => format!("[{}]", keys.join(", ")),
        };
        text = edit::with_key(&text, bound.name(), &value);
    }
    write(&file, &text)?;
    println!("They stay yours. Choose others under [keys] in {}.", place.short(&file));
    Ok(())
}

/// Programs that do the same as isle.
#[derive(Default)]
struct Rivals<'a> {
    names: Vec<&'static str>,
    /// Services that start some of them.
    units: Vec<&'static str>,
    /// Lines that start some of them, with the whole file.
    changes: Vec<(&'a PathBuf, &'a str, Vec<Change>)>,
    /// Those that run, and nothing tells why.
    stray: Vec<&'static str>,
}

impl<'a> Rivals<'a> {
    fn find(files: &'a [(PathBuf, String)]) -> Rivals<'a> {
        let (mut names, mut changes) = (Vec::new(), Vec::new());
        for (path, text) in files {
            let (found, rivals) = edit::without_rivals(text);
            if !found.is_empty() {
                names.extend(rivals);
                changes.push((path, text.as_str(), found));
            }
        }
        let units: Vec<&'static str> =
            edit::rivals().into_iter().filter(|name| has_unit(name)).collect();
        names.extend(&units);
        let stray: Vec<&'static str> = edit::rivals()
            .into_iter()
            .filter(|name| !names.contains(name) && !processes(name).is_empty())
            .collect();
        names.extend(&stray);
        names.sort_unstable();
        names.dedup();
        Rivals { names, units, changes, stray }
    }

    fn show(&self, place: &Place) {
        let names = self.names.join(", ");
        println!("\nThese do what isle does, and would be in its way: {names}\n");
        for (path, text, found) in &self.changes {
            for change in found {
                if let Change::Swap(at, to) = change {
                    let line = text.lines().nth(*at).unwrap_or_default().trim();
                    println!("    {}:{}", place.short(path), at + 1);
                    println!("      - {line}");
                    if let Some(to) = to {
                        println!("      + {to}");
                    }
                }
            }
        }
        for unit in &self.units {
            println!("    systemctl --user disable {unit}");
        }
        if !self.changes.is_empty() || !self.units.is_empty() {
            println!();
        }
    }

    /// Returns those to stop, and the services to turn off.
    fn turn_off(
        self,
        talk: &mut Talk,
        place: &Place,
        writes: &mut Vec<(PathBuf, String)>,
    ) -> Result<(Vec<&'static str>, Vec<&'static str>)> {
        if self.names.is_empty() || !talk.agrees(|| self.show(place), "Turn them off?")? {
            return Ok((Vec::new(), Vec::new()));
        }
        for (path, text, found) in self.changes {
            // The line for isle may be there already.
            let at = writes.iter().position(|(p, _)| p == path);
            let text = at.map_or_else(|| text.to_owned(), |at| writes.remove(at).1);
            writes.push((path.clone(), edit::apply(&text, &found, Comment::Lua)));
        }
        for name in self.stray {
            let hypr = place.short(&place.hypr);
            println!("Nothing in {hypr} starts {name}. If it comes back, look for what does.");
        }
        Ok((self.names, self.units))
    }
}

/// What hypridle needs to lock the screen with isle.
#[derive(Debug, PartialEq)]
enum Idle {
    /// Nothing, or it is not installed.
    Ready,
    /// A config, as there is none.
    New,
    /// Changes to the config that is there.
    Other(String, Vec<Change>),
}

impl Idle {
    fn find(place: &Place) -> Idle {
        match fs::read_to_string(place.hypridle()) {
            Ok(text) => match edit::hypridle(&text, &place.isle()) {
                changes if changes.is_empty() => Idle::Ready,
                changes => Idle::Other(text, changes),
            },
            Err(_) if in_path("hypridle") => Idle::New,
            Err(_) => Idle::Ready,
        }
    }
}

/// Have the screen lock by itself. Returns whether hypridle has to start again.
fn lock(talk: &mut Talk, place: &Place, idle: Idle) -> Result<bool> {
    let file = place.hypridle();
    let (text, changes) = match idle {
        Idle::Ready => return Ok(false),
        Idle::Other(text, changes) => (text, changes),
        Idle::New => {
            let show = || {
                println!("\nhypridle can lock the screen after five minutes, and before sleep.\n");
            };
            if !talk.agrees(show, "Set that up?")? {
                return Ok(false);
            }
            write(&file, &edit::new_hypridle(&place.isle()))?;
            let starts = |(_, text): &(PathBuf, String)| {
                text.lines().any(|l| l.contains("hypridle") && !l.trim_start().starts_with("--"))
            };
            if !place.lua().iter().any(starts) && !has_unit("hypridle") {
                let line = "hl.on(\"hyprland.start\", function() hl.exec_cmd(\"hypridle\") end)";
                let text = fs::read_to_string(place.main())?;
                change(&place.main(), &edit::append(&text, line, Comment::Lua))?;
            }
            return Ok(true);
        }
    };
    let show = || {
        println!("\nhypridle can lock the screen with isle. In {}:\n", place.short(&file));
        for change in &changes {
            match change {
                Change::Swap(at, to) => {
                    println!("    - {}", text.lines().nth(*at).unwrap_or_default().trim());
                    println!("    + {}", to.as_deref().unwrap_or_default());
                }
                Change::Add(_, line) => println!("    + {}", line.trim()),
            }
        }
        println!();
    };
    if !talk.agrees(show, "Change it?")? {
        return Ok(false);
    }
    change(&file, &edit::apply(&text, &changes, Comment::Hash))?;
    Ok(true)
}

/// Start isle, or the new version of it.
fn start() -> Result<()> {
    if let Some(pid) = ipc::running() {
        let exe = fs::read_link(format!("/proc/{}/exe", pid.as_raw_nonzero())).unwrap_or_default();
        if exe == Path::new(&this()) {
            return Ok(());
        }
        // An older one, whose file has been replaced.
    }
    restart()
}

/// End the island of this compositor, and start the isle that this is.
pub fn restart() -> Result<()> {
    // Without it nothing would start the next one, so the old one stays.
    hyprland::config_errors().context("Hyprland does not answer")?;
    end()?;
    let path = this();
    // A shell takes it apart.
    hyprland::start_program(&format!("'{}'", path.replace('\'', "'\\''")))?;
    for _ in 0..60 {
        if ipc::running().is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    bail!("isle does not start. Run `{path}` to see why");
}

/// End the island, by force if it does not listen.
fn end() -> Result<()> {
    let Some(island) = ipc::running() else { return Ok(()) };
    let is_gone = || {
        (0..200).any(|_| {
            thread::sleep(Duration::from_millis(10));
            test_kill_process(island).is_err()
        })
    };
    if ipc::send("quit").is_ok() && is_gone() {
        return Ok(());
    }
    // The keeper goes first, or it would start another one.
    for pid in keeper(island).into_iter().chain([island]) {
        let _ = kill_process(pid, Signal::KILL);
    }
    if is_gone() { Ok(()) } else { bail!("the isle that runs does not end") }
}

/// The process that brings an island back. In a terminal without one, the parent
/// is some other program.
fn keeper(island: Pid) -> Option<Pid> {
    let exe = |pid: u32| {
        let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        // Only one of them may have started before an update.
        Some(path.to_string_lossy().trim_end_matches(" (deleted)").to_owned())
    };
    let island = island.as_raw_nonzero().get() as u32;
    let parent = *hyprland::ancestry(island).get(1)?;
    Pid::from_raw(parent as i32).filter(|_| exe(parent).is_some_and(|p| Some(p) == exe(island)))
}

/// What else would be nice to have.
fn hints() -> Result<()> {
    let (config, problems) = Config::load();
    if !problems.is_empty() {
        println!("\nTo fix in the settings:");
    }
    for problem in problems {
        println!("    {problem}");
    }
    let mut missing = Vec::new();
    if config.font == Config::default().font && !text::is_installed(&config.font) {
        missing.push(("ttf-cascadia-code-nerd", "the font isle is made for"));
    }
    if !in_path("hypridle") {
        missing.push(("hypridle", "locks the screen by itself. Run setup again after that"));
    }
    if missing.is_empty() {
        return Ok(());
    }
    println!("\nNice to have:");
    for (package, why) in &missing {
        println!("    {package:<24} {why}");
    }
    if in_path("pacman") {
        let names: Vec<&str> = missing.iter().map(|(package, _)| *package).collect();
        println!("\n    sudo pacman -S {}", names.join(" "));
    }
    Ok(())
}

fn undo(talk: &mut Talk) -> Result<()> {
    let place = Place::new();
    let mut writes: Vec<(PathBuf, String)> = place
        .lua()
        .into_iter()
        .filter_map(|(path, text)| Some((path, edit::restore(&text, Comment::Lua)?)))
        .collect();
    let idle = place.hypridle();
    let text = fs::read_to_string(&idle).unwrap_or_default();
    let own = text == edit::new_hypridle(&place.isle());
    writes.extend(edit::restore(&text, Comment::Hash).map(|text| (idle.clone(), text)));
    let units = fs::read_to_string(units_path()).unwrap_or_default();
    if writes.is_empty() && !own && units.is_empty() {
        println!("There is nothing from `isle setup` to take back.");
        return Ok(());
    }
    println!("This puts back what `isle setup` changed in:\n");
    for path in writes.iter().map(|(path, _)| path).chain(own.then_some(&idle)) {
        println!("    {}", place.short(path));
    }
    println!();
    if !talk.ask("Go on?")? {
        return Ok(());
    }
    for (path, text) in &writes {
        put_back(path, text)?;
    }
    if own {
        fs::remove_file(&idle)?;
    }
    for unit in units.lines() {
        systemctl(&["enable", "--now", unit]);
    }
    if !units.is_empty() {
        fs::remove_file(units_path())?;
    }
    if env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        hyprland::ask(&["reload".into()])?;
        let locks = own || writes.iter().any(|(path, _)| *path == idle);
        if locks {
            stop("hypridle");
        }
        if locks && !own {
            hyprland::start_program("hypridle")?;
        }
        if ipc::running().is_some() {
            ipc::send("quit")?;
        }
    }
    println!("\nisle is off. What it replaced is back when you log in again.");
    println!("Your settings stay in {}.", place.short(config::path().parent().unwrap_or(&idle)));
    if this() == "/usr/bin/isle" {
        println!("To remove the program: sudo pacman -R isle");
    } else {
        let files = installed(&place.home, Path::new(&this()));
        let files: Vec<String> = files.iter().map(|path| place.short(path)).collect();
        println!("To remove the program: rm -r {}", files.join(" "));
    }
    Ok(())
}

/// The program and what came with it, as far as it is there.
fn installed(home: &Path, exe: &Path) -> Vec<PathBuf> {
    let prefix = exe.parent().and_then(Path::parent).unwrap_or(home);
    let mut all: Vec<PathBuf> = SHARED.map(|file| prefix.join("share").join(file)).into();
    // Setup may have put something there as well.
    all.push(home.join(".local/share/isle"));
    all.sort();
    all.dedup();
    all.retain(|path| path.exists());
    all.insert(0, exe.to_owned());
    all
}

/// Services that setup turned off, to turn them on again.
fn units_path() -> PathBuf {
    config::history_path().with_file_name("services-off")
}

fn has_unit(name: &str) -> bool {
    let mut ask = Command::new("systemctl");
    ask.args(["--user", "--quiet", "is-enabled", name]);
    quietly(&mut ask)
}

fn systemctl(args: &[&str]) {
    if !quietly(Command::new("systemctl").arg("--user").args(args)) {
        println!("This did not work: systemctl --user {}", args.join(" "));
    }
}

fn quietly(command: &mut Command) -> bool {
    let command = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.status().is_ok_and(|s| s.success())
}

/// Programs of this name that belong to this session. There may be another one,
/// such as on another terminal, or this one may be inside of it.
fn processes(name: &str) -> Vec<Pid> {
    let Ok(here) = env::var("HYPRLAND_INSTANCE_SIGNATURE") else { return Vec::new() };
    let here = format!("HYPRLAND_INSTANCE_SIGNATURE={here}");
    let ours = |pid: i32| {
        let dir = PathBuf::from(format!("/proc/{pid}"));
        let mine = fs::metadata(&dir)
            .is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == getuid().as_raw());
        let called = fs::read_to_string(dir.join("comm")).is_ok_and(|c| c.trim() == name);
        mine && called
            && fs::read(dir.join("environ"))
                .is_ok_and(|e| e.split(|b| *b == 0).any(|v| v == here.as_bytes()))
    };
    let all = fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = all.filter_map(|e| e.file_name().to_str()?.parse().ok());
    pids.filter(|pid| ours(*pid)).filter_map(Pid::from_raw).collect()
}

fn stop(name: &str) {
    for pid in processes(name) {
        let _ = kill_process(pid, Signal::TERM);
    }
    for _ in 0..20 {
        if processes(name).is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_keys_that_are_in_use() {
        let bind = |modmask, key: &str, description: &str| Bind {
            modmask,
            key: key.into(),
            description: description.into(),
            ..Bind::default()
        };
        let binds = [bind(64, "W", "close"), bind(65, "t", ""), bind(64, "SPACE", "isle apps")];
        assert_eq!(taken("SUPER + W", &binds).unwrap().description, "close");
        assert!(taken("super+shift+T", &binds).is_some());
        for free in ["SUPER + SPACE", "W", "SUPER + CTRL + W", "SUPER + X"] {
            assert!(taken(free, &binds).is_none(), "{free}");
        }
        assert_eq!(parsed("F9"), Some((0, "f9".into())));
    }

    #[test]
    fn the_plan_has_only_what_will_change() {
        let place = Place { home: "/home/me".into(), hypr: "/home/me/.config/hypr".into() };
        let bind =
            Bind { modmask: 64, key: "D".into(), description: "files".into(), ..Bind::default() };
        let (wanted, binds) = ([(Bound::Dnd, "SUPER + D".to_owned())], [bind]);
        let rivals = Rivals { names: vec!["mako", "waybar"], ..Rivals::default() };
        let all = plan(&place, false, &clashes(&wanted, &binds), &rivals, &Idle::New);
        for part in [
            "at the end of ~/.config/hypr/hyprland.lua",
            "SUPER + D            now: files              isle: dnd",
            "turn off mako, waybar,",
            "after five minutes",
            "setup --undo",
        ] {
            assert!(all.contains(part), "{part} in {all}");
        }
        let little = plan(&place, true, &[], &Rivals::default(), &Idle::Other("".into(), vec![]));
        assert_eq!(little.matches("  - ").count(), 1, "{little}");
    }

    #[test]
    fn enter_means_yes() {
        for (typed, answer) in [
            ("\n", Answer::Yes),
            ("y\n", Answer::Yes),
            (" No\n", Answer::No),
            ("c\n", Answer::Choose),
        ] {
            assert_eq!(Answer::parse(typed), answer, "{typed:?}");
        }
    }

    #[test]
    fn own_keys_replace_the_usual_ones() {
        let keys = |text: &str| wanted(&Config::parse(text).0);
        let usual = keys("");
        assert!(usual.contains(&(Bound::Apps, "SUPER + R".into())));
        let own = keys("[keys]\napps = 'F1'\nload = false\ntime = true");
        assert!(own.contains(&(Bound::Apps, "F1".into())));
        assert!(!own.iter().any(|(b, _)| *b == Bound::Load));
        assert_eq!(own.len(), usual.len() - 2);
    }

    #[test]
    fn knows_what_was_installed() {
        let home = env::temp_dir().join(format!("isle-installed-{}", std::process::id()));
        let share = home.join(".local/share");
        for file in &SHARED[..3] {
            fs::create_dir_all(share.join(file)).unwrap();
        }
        let exe = home.join(".local/bin/isle");
        let all =
            [exe.clone(), share.join(SHARED[2]), share.join(SHARED[0]), share.join(SHARED[1])];
        assert_eq!(installed(&home, &exe), all);
        // One that was only built, and then connected.
        let exe = home.join("isle/target/release/isle");
        assert_eq!(installed(&home, &exe), [exe.clone(), share.join("isle")]);
        fs::remove_dir_all(home).unwrap();
        // Nothing else ends up there.
        let script = include_str!("../../install.sh");
        let shared = script.lines().filter_map(|l| l.trim().strip_prefix("share "));
        let mut count = 0;
        for to in shared.filter_map(|files| files.split(' ').nth(1)) {
            let to = to.trim_matches('"');
            assert!(SHARED.iter().any(|known| to.starts_with(known)), "{to}");
            count += 1;
        }
        assert!(count >= SHARED.len());
    }

    #[test]
    fn only_isle_itself_is_a_keeper() {
        // What started the tests is another program.
        assert_eq!(keeper(rustix::process::getpid()), None);
        let mut shell = Command::new("sh");
        let mut shell = shell.args(["-c", "sh -c 'echo $$; read line'; :"]);
        shell = shell.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut shell = shell.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(shell.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let inner = Pid::from_raw(line.trim().parse().unwrap()).unwrap();
        assert_eq!(keeper(inner), Some(Pid::from_child(&shell)));
        drop(shell.stdin.take());
        shell.wait().unwrap();
    }

    #[test]
    fn only_finds_programs_of_this_session() {
        let mut sleep = Command::new("sleep");
        let mut child =
            sleep.arg("20").env("HYPRLAND_INSTANCE_SIGNATURE", "other").spawn().unwrap();
        thread::sleep(Duration::from_millis(50));
        let pid = Pid::from_child(&child);
        assert!(!processes("sleep").contains(&pid));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
