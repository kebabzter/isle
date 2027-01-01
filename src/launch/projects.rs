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
    /// Such as `$3`. Names may contain characters that mean something in a target.
    id: String,
    name: String,
    dir: PathBuf,
    /// Unix time of the last activity in it.
    at: i64,
}

pub fn scan(dirs: &[PathBuf], home: &Path) -> Vec<Entry> {
    let sessions = sessions();
    let mut entries: Vec<Entry> =
        projects(dirs).into_iter().map(|dir| convert(dir, home, &sessions)).collect();
    entries.sort_by_cached_key(|e| (e.title.to_lowercase(), e.detail.clone()));
    entries
}

/// The projects below the given folders, up to two levels deep.
fn projects(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        for child in folders(dir) {
            if is_container(&child) {
                found.extend(folders(&child));
            }
            found.push(child);
        }
    }
    let mut seen = HashSet::new();
    found.retain(|dir| seen.insert(dir.clone()));
    found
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
        target: Target::Project(dir),
        ..Entry::default()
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
    let format = "#{session_activity}:#{session_id}:#{session_name}:#{session_path}";
    let list = tmux(&["list-sessions", "-F", format]).unwrap_or_default();
    list.lines().filter_map(parse_session).collect()
}

/// tmux allows no colon in the name of a session.
fn parse_session(line: &str) -> Option<Session> {
    let mut parts = line.splitn(4, ':');
    let at = parts.next()?.parse().ok()?;
    let mut next = || parts.next();
    Some(Session { at, id: next()?.into(), name: next()?.into(), dir: next()?.into() })
}

/// The name that the `tmux-sessionizer` script would give a session.
fn name_for(dir: &Path) -> String {
    dir.file_name().unwrap_or_default().to_string_lossy().replace(['.', ':'], "_")
}

/// The session of a project, if it is running.
fn session_of<'a>(
    dir: &Path,
    sessions: &'a [Session],
    projects: &[PathBuf],
) -> Option<&'a Session> {
    // One with the right name may have been started by hand from some other
    // folder. If that is a project too, the session belongs to that one.
    let by_hand = |s: &&Session| {
        s.name == name_for(dir)
            && s.dir.file_name() != dir.file_name()
            && !projects.contains(&s.dir)
    };
    sessions.iter().find(|s| s.dir == dir).or_else(|| sessions.iter().find(by_hand))
}

/// A name for a new session. Projects that are called the same, such as
/// `client`, get the folders above them in front.
fn free_name(dir: &Path, sessions: &[Session]) -> String {
    let free = |name: &String| sessions.iter().all(|s| s.name != *name);
    let mut name = String::new();
    for part in dir.ancestors().filter(|d| d.file_name().is_some()) {
        name = if name.is_empty() { name_for(part) } else { format!("{}-{name}", name_for(part)) };
        if free(&name) {
            return name;
        }
    }
    (2..).map(|n| format!("{name}-{n}")).find(free).unwrap_or(name)
}

/// Go to the session of a project, starting it if needed. `focus` brings the
/// window of a process to the front, if it has one.
pub fn enter(
    dir: &Path,
    dirs: &[PathBuf],
    terminal: &str,
    focus: impl Fn(u32) -> bool,
) -> Result<()> {
    for program in ["tmux", terminal] {
        if !in_path(program) {
            bail!("{program} is not installed");
        }
    }
    let sessions = sessions();
    let id = match session_of(dir, &sessions, &projects(dirs)) {
        Some(session) => session.id.clone(),
        None => {
            let path = dir.to_str().context("the name of the folder is not valid text")?;
            // tmux fills in formats such as `#S` here.
            let plain = |text: &str| text.replace('#', "##");
            let (name, path) = (plain(&free_name(dir, &sessions)), plain(path));
            let new = ["new-session", "-d", "-P", "-F", "#{session_id}", "-s", &name, "-c", &path];
            tmux(&new)?.trim().to_owned()
        }
    };
    if visit(&id, &id, focus)? {
        return Ok(());
    }
    let attach = ["tmux", "attach-session", "-t", &id].map(Into::into);
    let line = super::run::in_terminal(terminal, None, &attach);
    super::run::detach(&line.iter().map(String::as_str).collect::<Vec<_>>(), dir)
}

/// Show a session, window or pane in a terminal that has tmux open. Returns
/// whether there is one.
fn visit(session: &str, target: &str, focus: impl Fn(u32) -> bool) -> Result<bool> {
    for client in clients(session) {
        if focus(client.pid) {
            if client.session != target {
                tmux(&["switch-client", "-c", &client.tty, "-t", target])?;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// The tmux pane that one of these processes runs in, and the process of a
/// terminal that shows tmux. The parents of a process end at the tmux server,
/// which belongs to no terminal.
pub fn pane_of(pids: &[u32]) -> Option<(String, u32)> {
    let comm = |pid: &u32| fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    if !pids.iter().any(|pid| comm(pid).starts_with("tmux: server")) {
        return None;
    }
    let list = tmux(&["list-panes", "-a", "-F", "#{pane_pid} #{pane_id} #{session_id}"]).ok()?;
    let (pane, session) = find_pane(&list, pids)?;
    Some((pane, clients(&session).first()?.pid))
}

/// The pane and session of the nearest of these processes.
fn find_pane(list: &str, pids: &[u32]) -> Option<(String, String)> {
    let panes: Vec<(u32, &str, &str)> = list
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            Some((parts.next()?.parse().ok()?, parts.next()?, parts.next()?))
        })
        .collect();
    let of = |pid: &u32| panes.iter().find(|(shell, ..)| shell == pid);
    pids.iter().find_map(of).map(|(_, pane, session)| (pane.to_string(), session.to_string()))
}

/// Go to a tmux pane.
pub fn enter_pane(pane: &str, focus: impl Fn(u32) -> bool) -> Result<bool> {
    let session = tmux(&["display-message", "-p", "-t", pane, "#{session_id}"])?;
    visit(session.trim(), pane, focus)
}

#[derive(Debug, PartialEq)]
struct Client {
    pid: u32,
    tty: String,
    /// The id of the session it shows.
    session: String,
    at: i64,
}

/// Terminals attached to tmux. Those that show the session already come first,
/// then the ones used last.
fn clients(session: &str) -> Vec<Client> {
    let format = "#{client_activity}:#{client_pid}:#{session_id}:#{client_name}";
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
    fn finds_the_pane_of_a_process() {
        let list = "100 %0 $0\n200 %4 $1\nbroken\n";
        assert_eq!(find_pane(list, &[7, 200, 50]), Some(("%4".into(), "$1".into())));
        assert_eq!(find_pane(list, &[7]), None);
    }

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
        let running = [
            s("5:$0:web:/dev/work/web"),
            s("9:$1:notes:/home/x"),
            s("7:$2:other:/dev/app:2"),
            s("7:$3:play-web:/dev/play-web"),
            s("7:$4:site_com:/dev/site.com"),
        ];
        assert_eq!(running[2].dir, Path::new("/dev/app:2"));
        let projects = running.iter().map(|s| s.dir.clone()).filter(|d| d != "/home/x");
        let projects: Vec<PathBuf> = projects.collect();
        let pick = |dir| {
            let dir = Path::new(dir);
            let there = session_of(dir, &running, &projects).map(|s| s.id.clone());
            there.unwrap_or_else(|| free_name(dir, &running))
        };
        assert_eq!(pick("/dev/app:2"), "$2");
        assert_eq!(pick("/dev/work/web"), "$0");
        assert_eq!(pick("/dev/notes"), "$1");
        assert_eq!(pick("/dev/new.app"), "new_app");
        // Never the session of another project, whatever it is called.
        assert_eq!(pick("/dev/play/web"), "dev-play-web");
        assert_eq!(pick("/dev/site_com"), "dev-site_com");
        assert_eq!(pick("/web"), "web-2");
        assert_eq!(parse_session("nonsense"), None);
    }

    #[test]
    fn a_missing_terminal_is_reported() {
        let enter = |terminal| enter(Path::new("/"), &[], terminal, |_| false);
        // Without tmux it says that first.
        let expected = if in_path("tmux") { "isle-no-terminal" } else { "tmux" };
        let error = enter("isle-no-terminal").unwrap_err().to_string();
        assert_eq!(error, format!("{expected} is not installed"));
    }

    #[test]
    fn reads_clients() {
        let client = parse_client("17:4227:$5:/dev/pts/3").unwrap();
        let expected = Client { at: 17, pid: 4227, session: "$5".into(), tty: "/dev/pts/3".into() };
        assert_eq!(client, expected);
        assert_eq!(parse_client("17:x:$5:/dev/pts/3"), None);
    }
}
