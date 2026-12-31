use std::{
    env,
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    thread,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::{Tx, watch};
use crate::state::{Event, Hypr, Monitor, Workspace};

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

pub fn next_layout() {
    send(vec!["switchxkblayout current next".into()]);
}

pub fn start(tx: Tx) {
    watch("hyprland", move || follow(&tx));
}

/// Events after which workspaces, monitors or layouts may differ.
const RELEVANT: [&str; 12] = [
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
];

fn follow(tx: &Tx) -> Result<()> {
    // Subscribe before the first query, so nothing falls in between.
    let mut events = UnixStream::connect(socket(".socket2.sock")?)?;
    let mut keyboard = None;
    tx.send(Event::Hypr(query(None)?))?;
    let mut pending = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = events.read(&mut chunk)?;
        if n == 0 {
            bail!("event socket closed");
        }
        pending.extend_from_slice(&chunk[..n]);
        // One read often holds several events. Answer them with one query.
        let Some(end) = pending.iter().rposition(|b| *b == b'\n') else { continue };
        let lines: Vec<u8> = pending.drain(..=end).collect();
        if digest(&String::from_utf8_lossy(&lines), &mut keyboard) {
            tx.send(Event::Hypr(query(keyboard.as_deref())?))?;
        }
    }
}

/// Whether any of these events matter. Remembers the keyboard whose layout
/// changed last, since each keyboard has its own.
fn digest(lines: &str, keyboard: &mut Option<String>) -> bool {
    let mut relevant = false;
    for line in lines.lines() {
        let Some((name, data)) = line.split_once(">>") else { continue };
        if name == "activelayout" {
            *keyboard = data.split(',').next().map(str::to_owned);
        }
        relevant |= RELEVANT.contains(&name.trim_end_matches("v2"));
    }
    relevant
}

fn query(keyboard: Option<&str>) -> Result<Hypr> {
    parse(&request("j/workspaces")?, &request("j/monitors")?, &request("j/devices")?, keyboard)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWorkspace {
    id: i64,
    name: String,
    monitor: Option<String>,
    #[serde(default)]
    hasfullscreen: bool,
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

fn parse(workspaces: &str, monitors: &str, devices: &str, keyboard: Option<&str>) -> Result<Hypr> {
    let raw: Vec<RawWorkspace> = serde_json::from_str(workspaces).context("workspaces")?;
    let monitors: Vec<RawMonitor> = serde_json::from_str(monitors).context("monitors")?;
    let keyboards = serde_json::from_str::<Devices>(devices).context("devices")?.keyboards;

    let monitors = monitors
        .into_iter()
        .map(|m| Monitor {
            fullscreen: raw.iter().any(|w| w.id == m.active_workspace.id && w.hasfullscreen),
            name: m.name,
            focused: m.focused,
            workspace: m.active_workspace.id,
        })
        .collect();
    // Special workspaces have negative ids.
    let mut workspaces: Vec<Workspace> = raw
        .into_iter()
        .filter(|w| w.id > 0)
        .map(|w| Workspace { id: w.id, name: w.name, monitor: w.monitor.unwrap_or_default() })
        .collect();
    workspaces.sort_by_key(|w| w.id);

    let used = keyboards
        .iter()
        .find(|k| Some(k.name.as_str()) == keyboard)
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
        {"id":3,"name":"3","monitor":"eDP-1","hasfullscreen":true,"windows":1},
        {"id":-98,"name":"special:magic","monitor":"eDP-1","hasfullscreen":false},
        {"id":1,"name":"1","monitor":"HDMI-A-1","hasfullscreen":false}]"#;
    const MONITORS: &str = r#"[
        {"id":1,"name":"eDP-1","focused":true,"activeWorkspace":{"id":3,"name":"3"}},
        {"id":0,"name":"HDMI-A-1","focused":false,"activeWorkspace":{"id":1,"name":"1"}}]"#;
    const DEVICES: &str = r#"{"mice":[],"keyboards":[
        {"name":"power","layout":"us,bg","active_layout_index":0,"main":false},
        {"name":"laptop","layout":"us,bg","active_layout_index":0,"main":true},
        {"name":"keychron","layout":"us,bg","active_layout_index":1,"main":false}]}"#;

    #[test]
    fn reads_the_state() {
        let h = parse(WORKSPACES, MONITORS, DEVICES, None).unwrap();
        assert_eq!(h.workspaces.iter().map(|w| w.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(h.focused().unwrap().name, "eDP-1");
        assert!(h.fullscreen_on("eDP-1") && !h.fullscreen_on("HDMI-A-1"));
        assert_eq!((h.layouts.join("/"), h.layout), ("us/bg".into(), 0));
    }

    #[test]
    fn follows_the_keyboard_that_switched() {
        let mut keyboard = None;
        assert!(digest("activelayout>>keychron,Bulgarian (phonetic)\n", &mut keyboard));
        let h = parse(WORKSPACES, MONITORS, DEVICES, keyboard.as_deref()).unwrap();
        assert_eq!(h.layout, 1);
        // A keyboard that is gone falls back to the main one.
        assert_eq!(parse(WORKSPACES, MONITORS, DEVICES, Some("gone")).unwrap().layout, 0);
    }

    #[test]
    fn ignores_unrelated_events() {
        let mut keyboard = None;
        assert!(!digest("activewindow>>kitty,~\nwindowtitle>>55aa\nnonsense\n", &mut keyboard));
        assert!(digest("activewindow>>kitty,~\nworkspacev2>>3,3\n", &mut keyboard));
        assert_eq!(keyboard, None);
    }
}
