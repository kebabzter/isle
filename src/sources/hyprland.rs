use std::{
    env,
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::{Tx, watch};
use crate::{
    ipc,
    state::{Command, Event, Hypr, Monitor, Workspace},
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

/// Ask Hyprland for something without waiting for it.
fn send(commands: Vec<String>) {
    thread::spawn(move || {
        // The first form that works wins.
        for command in &commands {
            match request(command) {
                Ok(reply) if reply.trim() == "ok" => return,
                Ok(reply) => eprintln!("isle: hyprland: {command}: {}", reply.trim()),
                Err(e) => eprintln!("isle: hyprland: {e:#}"),
            }
        }
    });
}

pub fn focus_workspace(id: i64) {
    send(vec![
        format!("dispatch hl.dsp.focus({{ workspace = {id} }})"),
        // For setups still on hyprland.conf.
        format!("dispatch workspace {id}"),
    ]);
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
    // Up through its parents until one has a window.
    let parents = std::iter::successors(Some(pid), |pid| parent(*pid));
    let mut windows = parents.filter_map(|pid| list.iter().find(|c| c.pid == pid as i64));
    windows.next().is_some_and(|c| focus_window(&c.address))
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

/// `org.pulseaudio.pavucontrol` belongs to `pavucontrol`, and
/// `org.gnome.Calendar` to `gnome-calendar`.
fn belongs(class: &str, program: &str) -> bool {
    let plain = |name: &str| name.to_lowercase().replace('-', ".");
    let (class, program) = (plain(class), plain(program));
    class == program || class.ends_with(&format!(".{program}"))
}

fn focus_window(address: &str) -> bool {
    // Hyprland refuses while the panel still has the keyboard, which it gives
    // back at about the same time. So ask until it worked.
    for _ in 0..20 {
        let lua = format!("dispatch hl.dsp.focus({{ window = \"address:{address}\" }})");
        if !request(&lua).is_ok_and(|reply| reply.trim() == "ok") {
            // For setups still on hyprland.conf.
            let _ = request(&format!("dispatch focuswindow address:{address}"));
        }
        thread::sleep(Duration::from_millis(15));
        let active = request("j/activewindow").unwrap_or_default();
        if serde_json::from_str::<Window>(&active).is_ok_and(|w| w.address == address) {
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
const RELEVANT: [&str; 15] = [
    "urgent",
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
        for command in commands(&String::from_utf8_lossy(&lines)) {
            tx.send(Event::Command(command))?;
        }
        if digest(&String::from_utf8_lossy(&lines), &mut seen) {
            tx.send(Event::Hypr(query(&mut seen)?))?;
        }
    }
}

/// Commands sent through Hyprland itself with `hl.dsp.event("isle hold")`. This
/// saves starting a process each time the main key is pressed.
fn commands(lines: &str) -> impl Iterator<Item = Command> {
    lines.lines().filter_map(|l| ipc::parse(l.strip_prefix("custom>>isle ")?.trim()))
}

/// What only the events tell.
#[derive(Default)]
struct Seen {
    /// The keyboard whose layout changed last, since each has its own.
    keyboard: Option<String>,
    /// Addresses of windows that want attention, the latest last.
    urgent: Vec<String>,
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
                seen.urgent.retain(|address| address != data);
                seen.urgent.push(data.to_owned());
            }
            // It got the attention.
            "activewindowv2" if seen.urgent.iter().any(|address| address == data) => {
                seen.urgent.retain(|address| address != data);
                relevant = true;
            }
            _ => {}
        }
        relevant |= RELEVANT.contains(&name.trim_end_matches("v2"));
    }
    relevant
}

fn query(seen: &mut Seen) -> Result<Hypr> {
    let workspaces = request("j/workspaces")?;
    let monitors = request("j/monitors")?;
    let clients = request("j/clients")?;
    parse(&workspaces, &monitors, &clients, &request("j/devices")?, seen)
}

#[derive(Deserialize)]
struct RawWorkspace {
    id: i64,
    name: String,
    monitor: Option<String>,
}

#[derive(Deserialize)]
struct Window {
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
    /// 1 is maximized, which leaves room for bars. 2 is truly fullscreen.
    #[serde(default)]
    fullscreen: i32,
}

#[derive(Deserialize)]
struct Active {
    id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMonitor {
    name: String,
    focused: bool,
    active_workspace: Active,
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

/// The apps on a workspace, each once.
fn apps(clients: &[Client], workspace: i64) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for client in clients.iter().filter(|c| c.workspace.id == workspace) {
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
    let monitors: Vec<RawMonitor> = serde_json::from_str(monitors).context("monitors")?;
    let clients: Vec<Client> = serde_json::from_str(clients).context("clients")?;
    let covered = |id| clients.iter().any(|c| c.workspace.id == id && c.fullscreen >= 2);
    let keyboards = serde_json::from_str::<Devices>(devices).context("devices")?.keyboards;

    // Whoever looks at a workspace has seen what is on it.
    let visible = |id| monitors.iter().any(|m| m.active_workspace.id == id);
    // Events leave out the `0x` that addresses start with elsewhere.
    let caller = |address: &String| {
        let same = |c: &&Client| c.address.trim_start_matches("0x") == address;
        clients.iter().find(same).filter(|c| !visible(c.workspace.id))
    };
    seen.urgent.retain(|address| caller(address).is_some());
    let urgent = |id| {
        let callers = seen.urgent.iter().rev().filter_map(caller);
        callers.filter(|c| c.workspace.id == id).map(|c| short(&c.class)).next()
    };
    let urgent: Vec<Option<String>> = raw.iter().map(|w| urgent(w.id)).collect();

    let monitors = monitors
        .into_iter()
        .map(|m| Monitor {
            fullscreen: covered(m.active_workspace.id),
            name: m.name,
            focused: m.focused,
            workspace: m.active_workspace.id,
        })
        .collect();
    // Special workspaces have negative ids.
    let mut workspaces: Vec<Workspace> = raw
        .into_iter()
        .zip(urgent)
        .filter(|(w, _)| w.id > 0)
        .map(|(w, urgent)| Workspace {
            apps: apps(&clients, w.id),
            urgent,
            id: w.id,
            name: w.name,
            monitor: w.monitor.unwrap_or_default(),
        })
        .collect();
    workspaces.sort_by_key(|w| w.id);

    let used = keyboards
        .iter()
        .find(|k| Some(&k.name) == seen.keyboard.as_ref())
        .or_else(|| keyboards.iter().find(|k| k.main))
        .or(keyboards.first());
    let layouts: Vec<String> = used
        .map(|k| k.layout.split(',').map(|l| l.trim().to_owned()).collect())
        .unwrap_or_default();
    let layout = used.map_or(0, |k| k.active_layout_index).min(layouts.len().saturating_sub(1));
    Ok(Hypr { workspaces, monitors, layouts, layout })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKSPACES: &str = r#"[
        {"id":3,"name":"3","monitor":"eDP-1","windows":1},
        {"id":4,"name":"4","monitor":"eDP-1"},
        {"id":-98,"name":"special:magic","monitor":"eDP-1"},
        {"id":1,"name":"1","monitor":"HDMI-A-1"}]"#;
    const MONITORS: &str = r#"[
        {"id":1,"name":"eDP-1","focused":true,"activeWorkspace":{"id":3,"name":"3"}},
        {"id":0,"name":"HDMI-A-1","focused":false,"activeWorkspace":{"id":1,"name":"1"}}]"#;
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
        assert_eq!(h.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(), [1, 3, 4]);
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
    fn windows_call_until_someone_looks() {
        let mut seen = Seen::default();
        let urgent = |monitors: &str, seen: &mut Seen| {
            let h = parse(WORKSPACES, monitors, CLIENTS, DEVICES, seen).unwrap();
            h.workspaces.iter().find(|w| w.id == 4).unwrap().urgent.clone()
        };
        assert!(digest("urgent>>55d0c0\n", &mut seen));
        assert_eq!(urgent(MONITORS, &mut seen), Some("zen".into()));
        assert!(!digest("activewindowv2>>1234\n", &mut seen));
        assert!(digest("activewindowv2>>55d0c0\n", &mut seen));
        assert_eq!(urgent(MONITORS, &mut seen), None);
        // Looking at the workspace is enough, and it stays that way.
        digest("urgent>>55d0c0\n", &mut seen);
        assert_eq!(urgent(&MONITORS.replace("\"id\":3", "\"id\":4"), &mut seen), None);
        assert_eq!(urgent(MONITORS, &mut seen), None);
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
    fn ignores_unrelated_events() {
        let mut seen = Seen::default();
        assert!(!digest("activewindow>>kitty,~\nwindowtitle>>55aa\nnonsense\n", &mut seen));
        assert!(digest("activewindow>>kitty,~\nworkspacev2>>3,3\n", &mut seen));
        assert_eq!(seen.keyboard, None);
    }
}
