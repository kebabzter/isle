//! Project folders, and the tmux session of each.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

use super::{Entry, Target, run::in_path, short_path, touched_at};

/// A tmux session. Project folders share their name with it.
#[derive(Debug, PartialEq)]
struct Session {
    name: String,
    dir: PathBuf,
    /// Unix time of the last activity in it.
    at: i64,
}

/// The projects below the given folders, up to two levels deep.
pub fn scan(dirs: &[PathBuf], home: &Path) -> Vec<Entry> {
    let mut found = Vec::new();
    for dir in dirs {
        for child in folders(dir) {
            if is_container(&child) {
                found.extend(folders(&child));
            }
            found.push(child);
        }
    }
    let sessions = sessions();
    let mut seen = HashSet::new();
    found.retain(|dir| seen.insert(dir.clone()));
    let mut entries: Vec<Entry> =
        found.into_iter().map(|dir| convert(dir, home, &sessions)).collect();
    entries.sort_by_cached_key(|e| (e.title.to_lowercase(), e.detail.clone()));
    entries
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(items) = fs::read_dir(dir) else { return Vec::new() };
    items
        .flatten()
        .filter(|i| i.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|i| !i.file_name().as_encoded_bytes().starts_with(b"."))
        .map(|i| i.path())
        .collect()
}

/// Whether a folder holds projects rather than being one: it has a repository
/// in it, or nothing but folders.
fn is_container(dir: &Path) -> bool {
    if dir.join(".git").exists() {
        return false;
    }
    if folders(dir).iter().any(|d| d.join(".git").exists()) {
        return true;
    }
    let Ok(mut items) = fs::read_dir(dir) else { return false };
    !items.any(|i| {
        i.is_ok_and(|i| {
            !i.file_name().as_encoded_bytes().starts_with(b".")
                && i.file_type().is_ok_and(|t| !t.is_dir())
        })
    })
}

fn convert(dir: PathBuf, home: &Path, sessions: &[Session]) -> Entry {
    let session = sessions.iter().find(|s| s.dir == dir);
    // The folder only notices new files. Git notices every commit and checkout.
    let touched = [dir.clone(), dir.join(".git"), dir.join(".git/index")];
    let touched = touched.iter().map(|p| touched_at(p)).max().unwrap_or(0);
    Entry {
        key: format!("dir:{}", dir.display()),
        title: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        detail: short_path(dir.parent().unwrap_or(Path::new("/")), home),
        at: touched.max(session.map_or(0, |s| s.at)),
        open: session.is_some(),
        keywords: String::new(),
        target: Target::Project(dir),
    }
}

// ---- tmux ----

/// Run tmux and return what it prints.
fn tmux(args: &[&str]) -> Result<String> {
    // -u keeps names that are not ASCII.
    let out = Command::new("tmux")
        .arg("-u")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("cannot run tmux")?;
    if !out.status.success() {
        bail!("tmux: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The running sessions. None if there is no tmux server.
fn sessions() -> Vec<Session> {
    let format = "#{session_activity}:#{session_name}:#{session_path}";
    let list = tmux(&["list-sessions", "-F", format]).unwrap_or_default();
    list.lines().filter_map(parse_session).collect()
}

/// tmux allows no colon in the name of a session.
fn parse_session(line: &str) -> Option<Session> {
    let mut parts = line.splitn(3, ':');
    let at = parts.next()?.parse().ok()?;
    Some(Session { at, name: parts.next()?.into(), dir: parts.next()?.into() })
}

/// The session for a folder, and whether it is there already. New ones get the
/// name that the `tmux-sessionizer` script would give them.
fn session_for(dir: &Path, sessions: &[Session]) -> (String, bool) {
    let name =
        |d: &Path| d.file_name().unwrap_or_default().to_string_lossy().replace(['.', ':'], "_");
    if let Some(s) = sessions.iter().find(|s| s.dir == dir) {
        return (s.name.clone(), true);
    }
    let plain = name(dir);
    match sessions.iter().find(|s| s.name == plain) {
        // Another project with the same name, such as `client`.
        Some(s) if s.dir.file_name() == dir.file_name() => {
            let long = format!("{}-{plain}", dir.parent().map(name).unwrap_or_default());
            let there = sessions.iter().any(|s| s.name == long);
            (long, there)
        }
        // Started by hand from some other folder.
        Some(_) => (plain, true),
        None => (plain, false),
    }
}

/// Go to the session of a project, starting it if needed. `focus` brings the
/// window of a process to the front, if it has one.
pub fn enter(dir: &Path, terminal: &str, focus: impl Fn(u32) -> bool) -> Result<()> {
    if !in_path("tmux") {
        bail!("tmux is not installed");
    }
    let (name, there) = session_for(dir, &sessions());
    // The equals sign asks for exactly this name, not one that starts alike.
    let target = format!("={name}");
    if !there {
        let path = dir.to_str().context("the name of the folder is not valid text")?;
        tmux(&["new-session", "-d", "-s", &name, "-c", path])?;
    }
    for client in clients(&name) {
        if focus(client.pid) {
            if client.session != name {
                tmux(&["switch-client", "-c", &client.tty, "-t", &target])?;
            }
            return Ok(());
        }
    }
    super::run::detach(&[terminal, "-e", "tmux", "attach-session", "-t", &target], dir)
}

#[derive(Debug, PartialEq)]
struct Client {
    pid: u32,
    tty: String,
    session: String,
    at: i64,
}

/// Terminals attached to tmux. Those that show the session already come first,
/// then the ones used last.
fn clients(session: &str) -> Vec<Client> {
    let format = "#{client_activity}:#{client_pid}:#{client_session}:#{client_name}";
    let list = tmux(&["list-clients", "-F", format]).unwrap_or_default();
    let mut clients: Vec<Client> = list.lines().filter_map(parse_client).collect();
    clients.sort_by_key(|c| (c.session != session, -c.at));
    clients
}

fn parse_client(line: &str) -> Option<Client> {
    let mut parts = line.splitn(4, ':');
    let at = parts.next()?.parse().ok()?;
    let pid = parts.next()?.parse().ok()?;
    Some(Client { at, pid, session: parts.next()?.into(), tty: parts.next()?.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_into_folders_that_hold_projects() {
        let home = std::env::temp_dir().join(format!("isle-projects-{}", std::process::id()));
        let dev = home.join("dev");
        for dir in [
            "app/.git",
            "app/src",
            "learning/hello/src",
            "mixed/tool/.git",
            "plain/src",
            ".cache/x",
        ] {
            fs::create_dir_all(dev.join(dir)).unwrap();
        }
        fs::write(dev.join("mixed/notes.txt"), "").unwrap();
        fs::write(dev.join("plain/main.py"), "").unwrap();
        let found = scan(&[dev.clone(), dev.join("learning"), home.join("missing")], &home);
        fs::remove_dir_all(&home).unwrap();
        let seen: Vec<_> = found.iter().map(|e| (e.title.as_str(), e.detail.as_str())).collect();
        assert_eq!(
            seen,
            [
                ("app", "~/dev"),
                ("hello", "~/dev/learning"),
                ("learning", "~/dev"),
                ("mixed", "~/dev"),
                ("plain", "~/dev"),
                // `src` of hello: the second folder lists one level further.
                ("src", "~/dev/learning/hello"),
                ("tool", "~/dev/mixed"),
            ]
        );
    }

    #[test]
    fn sessions_are_found_by_folder_first() {
        let s = |line| parse_session(line).unwrap();
        let running = [s("5:web:/dev/work/web"), s("9:notes:/home/x"), s("7:other:/dev/app:2")];
        assert_eq!(running[2].dir, Path::new("/dev/app:2"));
        let pick = |dir| session_for(Path::new(dir), &running);
        assert_eq!(pick("/dev/app:2"), ("other".into(), true));
        assert_eq!(pick("/dev/work/web"), ("web".into(), true));
        assert_eq!(pick("/dev/play/web"), ("play-web".into(), false));
        assert_eq!(pick("/dev/notes"), ("notes".into(), true));
        assert_eq!(pick("/dev/site.com"), ("site_com".into(), false));
        assert_eq!(parse_session("nonsense"), None);
    }

    #[test]
    fn reads_clients() {
        let client = parse_client("17:4227:web:/dev/pts/3").unwrap();
        let expected =
            Client { at: 17, pid: 4227, session: "web".into(), tty: "/dev/pts/3".into() };
        assert_eq!(client, expected);
        assert_eq!(parse_client("17:x:web:/dev/pts/3"), None);
    }
}
