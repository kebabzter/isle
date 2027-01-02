use std::{
    env,
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::{Tx, watch};
use crate::{
    ipc,
    launch::{self, Window, belongs},
    state::{Call, Command, Event, Hypr, Monitor, Shortcut, Slide, Workspace},
};

fn socket(name: &str) -> Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    let instance = env::var_os("HYPRLAND_INSTANCE_SIGNATURE").context("Hyprland is not running")?;
    Ok(PathBuf::from(runtime).join("hypr").join(instance).join(name))
}

fn request(command: &str) -> Result<String> {
    let mut stream = UnixStream::connect(socket(".socket.sock")?)?;
    stream.write_all(command.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

/// Ask Hyprland for something. The first form that works wins.
pub fn ask(commands: &[String]) -> Result<()> {
    for command in commands {
        match request(command) {
            Ok(reply) if reply.trim() == "ok" => return Ok(()),
            Ok(reply) => eprintln!("isle: hyprland: {command}: {}", reply.trim()),
            Err(e) => eprintln!("isle: hyprland: {e:#}"),
        }
    }
    bail!("Hyprland did not do that")
}

/// The same, without waiting for it.
fn send(commands: Vec<String>) {
    thread::spawn(move || ask(&commands));
}

pub fn focus_workspace(name: &str) {
    let target = target(name);
    send(vec![
        format!("dispatch hl.dsp.focus({{ workspace = {target:?} }})"),
        // For setups still on hyprland.conf.
        format!("dispatch workspace {target}"),
    ]);
}

/// How to ask for a workspace: `3`, or `name:mail`.
fn target(name: &str) -> String {
    let numbered = name.parse::<u32>().is_ok();
    if numbered { name.to_owned() } else { format!("name:{name}") }
}

/// Go to a window of a program. Returns whether it has one.
pub fn focus_class(program: &str) -> bool {
    let list = clients().unwrap_or_default();
    let found = list.iter().filter(|c| belongs(&c.class, program));
    // The one used last.
    found.min_by_key(|c| c.focus_history).is_some_and(|c| focus_window(&c.address))
}

/// Go to the window that a process runs in, such as a shell in a terminal.
pub fn focus_process(pid: u32) -> bool {
    let list = clients().unwrap_or_default();
    window_of(ancestry(pid).into_iter(), &list).is_some_and(|c| focus_window(&c.address))
}

/// A process and those that started it.
pub fn ancestry(pid: u32) -> Vec<u32> {
    std::iter::successors(Some(pid), |pid| parent(*pid)).take(32).collect()
}

/// The window an app sent something from: that of its process, or else the one
/// used last that goes by one of these names.
pub fn window_of_app(pids: &[u32], names: &[&str]) -> Option<String> {
    let list = clients().unwrap_or_default();
    app_window(pids, names, &list).map(|c| c.address.clone())
}

fn app_window<'a>(pids: &[u32], names: &[&str], list: &'a [Client]) -> Option<&'a Client> {
    let latest = |of: &dyn Fn(&Client) -> bool| {
        list.iter().filter(|c| of(c)).min_by_key(|c| c.focus_history)
    };
    let named = |c: &Client| names.iter().any(|n| belongs(&c.class, n));
    // The nearest process with a window, as further up there may be the terminal
    // that the app was started from.
    pids.iter().find_map(|pid| latest(&|c| c.pid == *pid as i64)).or_else(|| latest(&named))
}

/// When a window that wants attention should simply get it.
static EXPECTED: Mutex<Option<Instant>> = Mutex::new(None);

/// An app was told to do something. Hyprland does not let it come to the front
/// by itself, so for a moment take its wish for the user's.
pub fn expect_window() {
    *EXPECTED.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Instant::now() + Duration::from_secs(1));
}

/// The window that the user is waiting for, if one of these events is about it.
fn expected(lines: &str) -> Option<String> {
    let address = lines.lines().rev().find_map(|l| l.strip_prefix("urgent>>"))?;
    let until = EXPECTED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (Instant::now() < until).then(|| format!("0x{address}"))
}

/// Go to an app after one of its notifications was opened, unless it came to
/// the front by itself.
pub fn follow_app(pids: &[u32], window: Option<&str>, names: &[&str]) {
    thread::sleep(Duration::from_millis(250));
    let list = clients().unwrap_or_default();
    let same = list.iter().find(|c| Some(c.address.as_str()) == window);
    let Some(target) = same.or_else(|| app_window(pids, names, &list)) else { return };
    // Which of its own windows it shows is up to the app.
    let active = active_window();
    if !list.iter().any(|c| c.address == active && c.pid == target.pid) {
        focus_window(&target.address);
    }
}

/// The window of the first of these processes that has any. A process with
/// several does not tell which of them it is.
fn window_of(pids: impl Iterator<Item = u32>, list: &[Client]) -> Option<&Client> {
    let windows = |pid: u32| list.iter().filter(move |c| c.pid == pid as i64);
    let mut windows = pids.map(windows).find(|w| w.clone().next().is_some())?;
    windows.next().filter(|_| windows.next().is_none())
}

/// All open windows, the one used last first.
pub fn windows() -> Vec<Window> {
    let mut list = clients().unwrap_or_default();
    list.sort_by_key(|c| c.focus_history);
    let convert = |c: Client| Window {
        place: match c.workspace.name.strip_prefix(SPECIAL) {
            Some(_) => format!("{} on scratchpad", short(&c.class)),
            None => format!("{} on {}", short(&c.class), c.workspace.name),
        },
        address: c.address,
        class: c.class,
        title: c.title,
    };
    list.into_iter().filter(|c| c.mapped).map(convert).collect()
}

/// What Hyprland says about the monitors.
pub fn monitors() -> String {
    request("j/monitors").unwrap_or_default()
}

fn clients() -> Result<Vec<Client>> {
    serde_json::from_str(&request("j/clients")?).context("clients")
}

fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name in brackets may contain anything, so read on after it.
    let parent = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?;
    (parent > 1).then_some(parent)
}

/// The address of the window with the keyboard. Empty on an empty workspace.
fn active_window() -> String {
    let active = request("j/activewindow").unwrap_or_default();
    serde_json::from_str(&active).map_or(String::new(), |w: ActiveWindow| w.address)
}

pub fn focus_window(address: &str) -> bool {
    // Hyprland refuses while the panel still has the keyboard, which it gives
    // back at about the same time. So ask until it worked.
    for _ in 0..20 {
        let lua = format!("dispatch hl.dsp.focus({{ window = \"address:{address}\" }})");
        if !request(&lua).is_ok_and(|reply| reply.trim() == "ok") {
            // For setups still on hyprland.conf.
            let _ = request(&format!("dispatch focuswindow address:{address}"));
        }
        thread::sleep(Duration::from_millis(15));
        if active_window() == address {
            return true;
        }
    }
    false
}

/// Switch to a keyboard layout by number, or to the next one.
pub fn set_layout(at: Option<usize>) {
    let which = at.map_or("next".into(), |at| at.to_string());
    send(vec![format!("switchxkblayout current {which}")]);
}

pub fn start(tx: Tx) {
    watch("hyprland", move || follow(&tx));
}

/// Events after which workspaces, monitors or layouts may differ.
const RELEVANT: [&str; 16] = [
    "urgent",
    "activespecial",
    "workspace",
    "createworkspace",
    "destroyworkspace",
    "moveworkspace",
    "renameworkspace",
    "focusedmon",
    "activelayout",
    "fullscreen",
    "monitoradded",
    "monitorremoved",
    "configreloaded",
    "movewindow",
    "closewindow",
    "openwindow",
];

fn follow(tx: &Tx) -> Result<()> {
    // Subscribe before the first query, so nothing falls in between.
    let mut events = UnixStream::connect(socket(".socket2.sock")?)?;
    let mut seen = Seen::default();
    tx.send(Event::Hypr(query(&mut seen)?))?;
    tx.send(Event::Shortcuts(shortcuts()))?;
    let mut pending = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = events.read(&mut chunk)?;
        if n == 0 {
            bail!("event socket closed");
        }
        pending.extend_from_slice(&chunk[..n]);
        // One read often holds several events. Answer them with one query.
        let Some(end) = pending.iter().rposition(|b| *b == b'\n') else {
            continue;
        };
        let lines: Vec<u8> = pending.drain(..=end).collect();
        let mut lines = String::from_utf8_lossy(&lines).into_owned();
        for command in commands(&lines) {
            tx.send(Event::Command(command))?;
        }
        if let Some(picking) = picking(&lines) {
            tx.send(Event::Picking(picking))?;
        }
        if let Some(address) = expected(&lines) {
            // No need to point it out as well.
            lines = lines
                .lines()
                .filter(|l| !l.starts_with("urgent>>"))
                .fold(String::new(), |all, line| all + line + "\n");
            thread::spawn(move || focus_window(&address));
        }
        if lines.lines().any(|l| l.starts_with("configreloaded>>")) {
            tx.send(Event::Shortcuts(shortcuts()))?;
        }
        if lines.lines().any(|l| l.starts_with("urgent>>")) {
            // Rare enough to look again, as one may be new.
            seen.browsers = launch::browsers();
        }
        if digest(&lines, &mut seen) {
            tx.send(Event::Hypr(query(&mut seen)?))?;
        }
    }
}

/// A key and what it does.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Bind {
    pub modmask: u32,
    pub key: String,
    pub description: String,
    /// What kind of thing it does, as `HL.Dispatcher(close)`.
    pub dispatcher: String,
}

/// All keys of Hyprland.
pub fn binds() -> Result<Vec<Bind>> {
    Ok(serde_json::from_str(&request("j/binds")?)?)
}

/// What Hyprland finds wrong with its config.
pub fn config_errors() -> Result<String> {
    Ok(request("configerrors")?.trim().to_owned())
}

/// Start a program as Hyprland would.
pub fn start_program(line: &str) -> Result<()> {
    let quoted = line.replace('\\', "\\\\").replace('"', "\\\"");
    ask(&[format!("dispatch hl.dsp.exec_cmd(\"{quoted}\")"), format!("dispatch exec {line}")])
}

/// The keys that lead to isle.
fn shortcuts() -> Vec<Shortcut> {
    let mut all = request("j/binds").map(|binds| described(&binds)).unwrap_or_default();
    for shortcut in &mut all {
        if let Ok(Command::Panel(Some(Slide::Own(name)))) = ipc::parse(&shortcut.command) {
            shortcut.tab = Some(name);
        }
    }
    all
}

/// With a config in Lua, Hyprland does not say what a key does. So those for
/// isle have the command as their description, such as `isle apps`.
fn described(binds: &str) -> Vec<Shortcut> {
    let binds: Vec<Bind> = serde_json::from_str(binds).unwrap_or_default();
    let command = |b: &Bind| Some(b.description.strip_prefix("isle ")?.trim().to_owned());
    let shortcut =
        |b: Bind| Some(Shortcut { command: command(&b)?, mods: b.modmask, name: b.key, tab: None });
    binds.into_iter().filter_map(shortcut).collect()
}

/// Commands sent through Hyprland itself with `hl.dsp.event("isle hold")`. This
/// saves starting a process each time the main key is pressed.
fn commands(lines: &str) -> impl Iterator<Item = Command> {
    lines.lines().filter_map(|l| ipc::parse(l.strip_prefix("custom>>isle ")?.trim()).ok())
}

/// Whether slurp is there now, if that changed. Most tools for screenshots use it
/// to pick an area, and take the picture once it is gone.
fn picking(lines: &str) -> Option<bool> {
    lines.lines().rev().find_map(|line| match line {
        "openlayer>>selection" => Some(true),
        "closelayer>>selection" => Some(false),
        _ => None,
    })
}

/// What only the events tell.
#[derive(Default)]
struct Seen {
    /// The keyboard whose layout changed last, since each has its own.
    keyboard: Option<String>,
    /// Addresses of windows that want attention, and how often they asked. The
    /// latest is last.
    urgent: Vec<(String, usize)>,
    /// What the windows of browsers are called.
    browsers: Vec<String>,
}

/// Whether any of these events matter. Remembers what cannot be asked for.
fn digest(lines: &str, seen: &mut Seen) -> bool {
    let mut relevant = false;
    for line in lines.lines() {
        let Some((name, data)) = line.split_once(">>") else {
            continue;
        };
        match name {
            "activelayout" => seen.keyboard = data.split(',').next().map(str::to_owned),
            "urgent" => {
                let before = seen.urgent.iter().position(|(address, _)| address == data);
                let times = before.map_or(0, |at| seen.urgent.remove(at).1);
                seen.urgent.push((data.to_owned(), times + 1));
            }
            // It got the attention.
            "activewindowv2" if seen.urgent.iter().any(|(address, _)| address == data) => {
                seen.urgent.retain(|(address, _)| address != data);
                relevant = true;
            }
            _ => {}
        }
        relevant |= RELEVANT.contains(&name.trim_end_matches("v2"));
    }
    relevant
}

/// Whether the screen is locked, by whatever program.
pub fn is_locked() -> Option<bool> {
    let reply: serde_json::Value = serde_json::from_str(&request("j/locked").ok()?).ok()?;
    reply.get("locked")?.as_bool()
}

/// How things are right now.
pub fn look() -> Result<Hypr> {
    query(&mut Seen::default())
}

fn query(seen: &mut Seen) -> Result<Hypr> {
    let workspaces = request("j/workspaces")?;
    let monitors = request("j/monitors")?;
    let clients = request("j/clients")?;
    parse(&workspaces, &monitors, &clients, &request("j/devices")?, seen)
}

#[derive(Deserialize)]
struct RawWorkspace {
    name: String,
    monitor: Option<String>,
}

#[derive(Deserialize)]
struct ActiveWindow {
    #[serde(default)]
    address: String,
}

#[derive(Deserialize)]
struct Client {
    #[serde(default)]
    address: String,
    #[serde(default)]
    pid: i64,
    /// 0 for the window used last.
    #[serde(default, rename = "focusHistoryID")]
    focus_history: i64,
    workspace: Active,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default = "yes")]
    mapped: bool,
    /// 1 is maximized, which leaves room for bars. 2 is truly fullscreen.
    #[serde(default)]
    fullscreen: i32,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Default, PartialEq)]
struct Active {
    /// The only thing that every workspace has. Scratchpads and named ones have
    /// no id since Hyprland 0.57.
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMonitor {
    name: String,
    focused: bool,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    active_workspace: Active,
    /// The scratchpad on top of it. Its name is empty if there is none.
    #[serde(default)]
    special_workspace: Active,
}

#[derive(Deserialize)]
struct Keyboard {
    name: String,
    layout: String,
    #[serde(default)]
    active_layout_index: usize,
    main: bool,
}

#[derive(Deserialize)]
struct Devices {
    keyboards: Vec<Keyboard>,
}

/// Scratchpads are called `special:magic`.
const SPECIAL: &str = "special:";

/// The apps on a workspace, each once.
fn apps(clients: &[Client], workspace: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for client in clients.iter().filter(|c| c.workspace.name == workspace) {
        let name = short(&client.class);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// `org.pwmt.zathura` becomes `zathura`, `app.zen_browser.zen` becomes `zen`.
fn short(class: &str) -> String {
    let last = class.trim_end_matches(".desktop").rsplit('.').find(|part| !part.is_empty());
    last.unwrap_or_default().to_lowercase()
}

fn parse(
    workspaces: &str,
    monitors: &str,
    clients: &str,
    devices: &str,
    seen: &mut Seen,
) -> Result<Hypr> {
    let raw: Vec<RawWorkspace> = serde_json::from_str(workspaces).context("workspaces")?;
    let mut monitors: Vec<RawMonitor> = serde_json::from_str(monitors).context("monitors")?;
    // As they stand on the desk.
    monitors.sort_by_key(|m| (m.x, m.y));
    let clients: Vec<Client> = serde_json::from_str(clients).context("clients")?;
    let covered =
        |name: &str| clients.iter().any(|c| c.workspace.name == name && c.fullscreen >= 2);
    let keyboards = serde_json::from_str::<Devices>(devices).context("devices")?.keyboards;

    // Whoever looks at a workspace has seen what is on it.
    let visible =
        |w: &Active| monitors.iter().any(|m| m.active_workspace == *w || m.special_workspace == *w);
    // Events leave out the `0x` that addresses start with elsewhere.
    let caller = |address: &String| {
        let same = |c: &&Client| c.address.trim_start_matches("0x") == address;
        clients.iter().find(same).filter(|c| !visible(&c.workspace))
    };
    seen.urgent.retain(|(address, _)| caller(address).is_some());
    let callers = seen.urgent.iter().filter_map(|(address, times)| Some((caller(address)?, times)));
    let callers: Vec<(&Client, &usize)> = callers.collect();
    let browses = |c: &Client| seen.browsers.iter().any(|name| name.eq_ignore_ascii_case(&c.class));
    let calls = callers.iter().map(|(c, times)| Call {
        links: if browses(c) { **times } else { 0 },
        window: c.address.clone(),
        app: short(&c.class),
        workspace: c.workspace.name.trim_start_matches(SPECIAL).to_owned(),
    });
    let calls = calls.collect();
    let urgent = |name: &str| {
        callers.iter().rfind(|(c, _)| c.workspace.name == name).map(|(c, _)| short(&c.class))
    };

    let monitors: Vec<Monitor> = monitors
        .into_iter()
        .map(|m| Monitor {
            fullscreen: covered(&m.active_workspace.name),
            name: m.name,
            focused: m.focused,
            workspace: m.active_workspace.name,
        })
        .collect();
    let mut workspaces: Vec<Workspace> = raw
        .into_iter()
        .filter(|w| !w.name.starts_with(SPECIAL))
        .map(|w| Workspace {
            apps: apps(&clients, &w.name),
            urgent: urgent(&w.name),
            name: w.name,
            monitor: w.monitor.unwrap_or_default(),
        })
        .collect();
    // By monitor, then by number, then those with a name.
    workspaces.sort_by_cached_key(|w| {
        let monitor = monitors.iter().position(|m| m.name == w.monitor);
        (monitor, w.name.parse::<u32>().unwrap_or(u32::MAX), w.name.clone())
    });

    let used = keyboards
        .iter()
        .find(|k| Some(&k.name) == seen.keyboard.as_ref())
        .or_else(|| keyboards.iter().find(|k| k.main))
        .or(keyboards.first());
    let layouts: Vec<String> = used
        .map(|k| k.layout.split(',').map(|l| l.trim().to_owned()).collect())
        .unwrap_or_default();
    let layout = used.map_or(0, |k| k.active_layout_index).min(layouts.len().saturating_sub(1));
    Ok(Hypr { workspaces, monitors, calls, layouts, layout })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKSPACES: &str = r#"[
        {"id":3,"name":"3","monitor":"eDP-1","windows":1},
        {"id":4,"name":"4","monitor":"eDP-1"},
        {"name":"special:magic","monitor":"eDP-1"},
        {"name":"mail","monitor":"eDP-1"},
        {"id":10,"name":"10","monitor":"eDP-1"},
        {"id":1,"name":"1","monitor":"HDMI-A-1"}]"#;
    const MONITORS: &str = r#"[
        {"id":1,"name":"eDP-1","focused":true,"activeWorkspace":{"id":3,"name":"3"},
         "specialWorkspace":{"address":"","type":"","name":""}},
        {"id":0,"name":"HDMI-A-1","x":-2560,"focused":false,"activeWorkspace":{"id":1,"name":"1"}}]"#;
    const CLIENTS: &str = r#"[
        {"workspace":{"id":3,"name":"3"},"class":"org.pwmt.zathura","fullscreen":2},
        {"workspace":{"id":3,"name":"3"},"class":"kitty","fullscreen":0},
        {"workspace":{"id":3,"name":"3"},"class":"kitty","fullscreen":0},
        {"workspace":{"id":4,"name":"4"},"class":"app.zen_browser.zen","address":"0x55d0c0"},
        {"workspace":{"id":1,"name":"1"},"fullscreen":1}]"#;
    const DEVICES: &str = r#"{"mice":[],"keyboards":[
        {"name":"power","layout":"us,bg","active_layout_index":0,"main":false},
        {"name":"laptop","layout":"us,bg","active_layout_index":0,"main":true},
        {"name":"keychron","layout":"us,bg","active_layout_index":1,"main":false}]}"#;

    #[test]
    fn reads_the_state() {
        let h = parse(WORKSPACES, MONITORS, CLIENTS, DEVICES, &mut Seen::default()).unwrap();
        let names: Vec<_> = h.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["1", "3", "4", "10", "mail"]);
        let right = MONITORS.replace("-2560", "1920");
        let h2 = parse(WORKSPACES, &right, CLIENTS, DEVICES, &mut Seen::default()).unwrap();
        let names: Vec<_> = h2.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["3", "4", "10", "mail", "1"], "by monitor, as they stand");
        assert_eq!((target("10"), target("mail")), ("10".into(), "name:mail".into()));
        assert_eq!(h.workspaces[1].apps, ["zathura", "kitty"]);
        assert!(h.workspaces[0].apps.is_empty());
        assert_eq!(h.focused().unwrap().name, "eDP-1");
        assert!(h.fullscreen_on("eDP-1") && !h.fullscreen_on("HDMI-A-1"));
        assert_eq!((h.layouts.join("/"), h.layout), ("us/bg".into(), 0));
    }

    #[test]
    fn follows_the_keyboard_that_switched() {
        let mut seen = Seen::default();
        assert!(digest("activelayout>>keychron,Bulgarian (phonetic)\n", &mut seen));
        let h = parse(WORKSPACES, MONITORS, CLIENTS, DEVICES, &mut seen).unwrap();
        assert_eq!(h.layout, 1);
        // A keyboard that is gone falls back to the main one.
        seen.keyboard = Some("gone".into());
        assert_eq!(parse(WORKSPACES, MONITORS, CLIENTS, DEVICES, &mut seen).unwrap().layout, 0);
    }

    #[test]
    fn notices_who_picks_an_area() {
        assert_eq!(picking("openlayer>>selection\nworkspace>>2\n"), Some(true));
        assert_eq!(picking("openlayer>>selection\ncloselayer>>selection\n"), Some(false));
        assert_eq!(picking("openlayer>>isle\ncloselayer>>selections\n"), None);
    }

    #[test]
    fn windows_call_until_someone_looks() {
        let mut seen = Seen::default();
        let urgent = |monitors: &str, seen: &mut Seen| {
            let h = parse(WORKSPACES, monitors, CLIENTS, DEVICES, seen).unwrap();
            h.workspaces.iter().find(|w| w.name == "4").unwrap().urgent.clone()
        };
        assert!(digest("urgent>>55d0c0\n", &mut seen));
        assert_eq!(urgent(MONITORS, &mut seen), Some("zen".into()));
        assert!(!digest("activewindowv2>>1234\n", &mut seen));
        assert!(digest("activewindowv2>>55d0c0\n", &mut seen));
        assert_eq!(urgent(MONITORS, &mut seen), None);
        // Looking at the workspace is enough, and it stays that way.
        digest("urgent>>55d0c0\n", &mut seen);
        assert_eq!(urgent(&MONITORS.replace("\"name\":\"3\"", "\"name\":\"4\""), &mut seen), None);
        assert_eq!(urgent(MONITORS, &mut seen), None);
    }

    #[test]
    fn counts_the_links_that_a_browser_opened() {
        let clients = r#"[{"workspace":{"name":"4"},"class":"app.zen_browser.zen","address":"0xab"},
            {"workspace":{"name":"4"},"class":"kitty","address":"0xcd"}]"#;
        let browsers = vec![String::new(), "App.zen_browser.zen".into()];
        let mut seen = Seen { browsers, ..Seen::default() };
        let mut links = |event: &str| {
            digest(event, &mut seen);
            let h = parse(WORKSPACES, MONITORS, clients, DEVICES, &mut seen).unwrap();
            h.calls.iter().map(|c| (c.app.clone(), c.links)).collect::<Vec<_>>()
        };
        assert_eq!(links("urgent>>ab\n"), [("zen".into(), 1)]);
        assert_eq!(links("urgent>>cd\nurgent>>ab\n"), [("kitty".into(), 0), ("zen".into(), 2)]);
        // From the start, once someone was there.
        assert_eq!(links("activewindowv2>>ab\n"), [("kitty".into(), 0)]);
        assert_eq!(links("urgent>>ab\n"), [("kitty".into(), 0), ("zen".into(), 1)]);
    }

    #[test]
    fn a_hidden_scratchpad_can_call_too() {
        let clients =
            r#"[{"workspace":{"name":"special:magic"},"class":"kitty","address":"0xab"}]"#;
        let mut seen = Seen::default();
        digest("urgent>>ab\n", &mut seen);
        let mut calls = |monitors: &str| {
            parse(WORKSPACES, monitors, clients, DEVICES, &mut seen).unwrap().calls
        };
        let (window, app, workspace) = ("0xab".into(), "kitty".into(), "magic".into());
        assert_eq!(calls(MONITORS), [Call { window, app, workspace, links: 0 }]);
        // Not once it is open.
        let open = r#""name":"special:magic"}"#;
        assert_eq!(calls(&MONITORS.replace(r#""name":""}"#, open)), []);
        assert!(digest("activespecial>>special:magic,eDP-1\n", &mut Seen::default()));
    }

    #[test]
    fn a_process_with_several_windows_is_no_answer() {
        let client = |pid, address: &str| Client {
            pid,
            address: address.into(),
            focus_history: 0,
            workspace: Active::default(),
            class: String::new(),
            title: String::new(),
            mapped: true,
            fullscreen: 0,
        };
        let list = [client(7, "a"), client(8, "b"), client(8, "c")];
        let find = |pids: &[u32]| window_of(pids.iter().copied(), &list).map(|c| c.address.clone());
        assert_eq!(find(&[5, 7, 8]), Some("a".into()));
        assert_eq!(find(&[5, 8, 7]), None);
        assert_eq!(find(&[5]), None);
    }

    #[test]
    fn notifications_lead_to_the_nearest_window() {
        let client = |address: &str, pid: i64, class: &str, focus_history| Client {
            address: address.into(),
            pid,
            class: class.into(),
            focus_history,
            ..serde_json::from_str(r#"{"workspace":{"name":"1"}}"#).unwrap()
        };
        let list = [
            client("0xa", 10, "kitty", 0),
            client("0xb", 20, "discord", 3),
            client("0xc", 30, "zen", 2),
            client("0xd", 30, "zen", 1),
            client("0xe", 40, "zen", 4),
        ];
        let to = |pids: &[u32], names: &[&str]| {
            app_window(pids, names, &list).map(|c| c.address.clone()).unwrap_or_default()
        };
        assert_eq!(to(&[20, 15, 10], &["discord"]), "0xb", "not the terminal it started in");
        assert_eq!(to(&[30], &["zen"]), "0xd", "the one used last");
        assert_eq!(to(&[40], &["zen"]), "0xe", "not one of another profile");
        assert_eq!(to(&[99], &["", "Zen"]), "0xd", "by name, as for a sandbox");
        assert_eq!(to(&[99], &["", "mail"]), "");
    }

    #[test]
    fn programs_are_recognised_by_their_windows() {
        for (class, program) in [
            ("Spotify", "spotify"),
            ("org.pulseaudio.pavucontrol", "pavucontrol"),
            ("org.gnome.Calendar", "gnome-calendar"),
            ("nmtui", "nmtui"),
        ] {
            assert!(belongs(class, program), "{class}");
        }
        assert!(!belongs("kitty", "nmtui") && !belongs("notspotify", "spotify"));
        assert_eq!(parent(std::process::id()), Some(std::os::unix::process::parent_id()));
    }

    #[test]
    fn accepts_commands_from_key_binds() {
        let lines =
            "custom>>isle hold\ncustom>>other hold\ncustom>>isle nonsense\ncustom>>isle release\n";
        assert_eq!(commands(lines).collect::<Vec<_>>(), [Command::Hold, Command::Release]);
    }

    #[test]
    fn finds_its_own_keys() {
        let binds = r#"[
            {"modmask": 64, "key": "Q", "description": "", "dispatcher": "HL.Dispatcher(exec_cmd)", "arg": "7"},
            {"modmask": 65, "key": "P", "description": "isle pdf", "dispatcher": "HL.Dispatcher(exec_cmd)", "arg": "8"},
            {"modmask": 64, "key": "E", "description": "an isle of files"}
        ]"#;
        let pdf = Shortcut { command: "pdf".into(), mods: 65, name: "P".into(), tab: None };
        assert_eq!(described(binds), [pdf]);
        assert_eq!(described("unknown request"), []);
    }

    #[test]
    fn ignores_unrelated_events() {
        let mut seen = Seen::default();
        assert!(!digest("activewindow>>kitty,~\nwindowtitle>>55aa\nnonsense\n", &mut seen));
        assert!(digest("activewindow>>kitty,~\nworkspacev2>>3,3\n", &mut seen));
        assert_eq!(seen.keyboard, None);
    }
}
