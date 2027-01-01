use std::{
    env,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

use super::{Entry, Target};
use crate::config::Config;

/// Whether a program exists, as a path or somewhere in `$PATH`.
pub fn in_path(bin: &str) -> bool {
    let runnable =
        |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if bin.contains('/') {
        return runnable(Path::new(bin));
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|dir| runnable(&dir.join(bin)))
}

fn command_line(entry: &Entry, config: &Config) -> Vec<String> {
    match &entry.target {
        Target::App { argv, terminal: true, .. } => in_terminal(&config.terminal, None, argv),
        Target::App { argv, .. } => argv.clone(),
        Target::Pdf(path) => {
            vec![config.pdf_viewer.clone(), path.to_string_lossy().into_owned()]
        }
        Target::Command { line, .. } => vec!["sh".into(), "-c".into(), line.clone()],
        // These have nothing to start.
        Target::Project(_) | Target::Window | Target::Copy(_) | Target::Hyprland(_) => Vec::new(),
    }
}

/// How to call isle, which may have been replaced since it started.
pub fn this() -> String {
    let path = env::current_exe().unwrap_or_default();
    let path = path.to_string_lossy();
    let path = path.trim_end_matches(" (deleted)");
    if in_path(path) { path.into() } else { "isle".into() }
}

/// The command line that runs another one in a terminal. The class tells its
/// window apart from others, as far as the terminal can do that.
pub fn in_terminal(terminal: &str, class: Option<&str>, argv: &[String]) -> Vec<String> {
    let mut full = vec![terminal.to_owned()];
    let name = terminal.rsplit('/').next().unwrap_or_default();
    match (name, class) {
        ("kitty" | "alacritty", Some(class)) => full.extend(["--class".into(), class.into()]),
        ("foot" | "footclient", Some(class)) => full.extend(["--app-id".into(), class.into()]),
        // This one only takes names with a dot.
        ("ghostty", Some(class)) => full.push(format!("--class=isle.{class}")),
        ("wezterm", class) => {
            full.push("start".into());
            full.extend(class.into_iter().flat_map(|c| ["--class".into(), c.into()]));
        }
        _ => {}
    }
    match name {
        "foot" | "footclient" => {}
        "wezterm" => full.push("--".into()),
        _ => full.push("-e".into()),
    }
    full.extend(argv.iter().cloned());
    full
}

/// A command line from the settings, and the class that its window will have.
pub fn tool(line: &str, terminal: &str) -> Option<(Entry, String)> {
    let mut argv: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    if argv.len() > 1 && argv[0] == "terminal" {
        let class = argv[1].rsplit('/').next().unwrap_or_default().to_owned();
        argv = in_terminal(terminal, Some(&class), &argv[1..]);
        let target = Target::App { argv, dir: None, terminal: false };
        return Some((Entry { title: class.clone(), target, ..Entry::default() }, class));
    }
    // Something in a terminal can only be told apart by a class of its own.
    let class = argv.iter().skip_while(|a| *a != "--class").nth(1).or(argv.first())?;
    let class = class.rsplit('/').next().unwrap_or_default().to_owned();
    let entry = Entry {
        title: class.clone(),
        target: Target::App { argv, dir: None, terminal: false },
        ..Entry::default()
    };
    Some((entry, class))
}

/// Start an entry in its own session, so it outlives the island.
pub fn run(entry: &Entry, config: &Config) -> Result<()> {
    let argv = command_line(entry, config);
    let bin = argv.first().context("empty command")?;
    let dir = match &entry.target {
        Target::App { dir: Some(dir), .. } if dir.is_dir() => dir.clone(),
        _ => config.home.clone(),
    };
    if !in_path(bin) {
        bail!("{bin} is not installed");
    }
    detach(&argv.iter().map(String::as_str).collect::<Vec<_>>(), &dir)
}

/// Start a command line in its own session.
pub fn detach(argv: &[&str], dir: &Path) -> Result<()> {
    let mut cmd = Command::new("setsid");
    cmd.arg("--fork").args(argv);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // `setsid --fork` returns at once, so waiting for it leaves no zombie.
    let status = cmd.current_dir(dir).status().context("cannot run setsid")?;
    if !status.success() {
        bail!("could not start {}", argv.first().unwrap_or(&""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(argv: &[&str], terminal: bool) -> Entry {
        Entry {
            target: Target::App {
                argv: argv.iter().map(|s| s.to_string()).collect(),
                dir: None,
                terminal,
            },
            ..Entry::default()
        }
    }

    #[test]
    fn wraps_terminal_apps_and_opens_pdfs() {
        let config = Config { terminal: "kitty".into(), ..Config::default() };
        assert_eq!(command_line(&app(&["htop"], true), &config), ["kitty", "-e", "htop"]);
        assert_eq!(command_line(&app(&["zen", "-P"], false), &config), ["zen", "-P"]);
        let pdf = Entry { target: Target::Pdf("/a b/c.pdf".into()), ..app(&[], false) };
        assert_eq!(command_line(&pdf, &config), ["xdg-open", "/a b/c.pdf"]);
    }

    #[test]
    fn tools_have_a_window_class() {
        let class = |line| tool(line, "kitty").map(|(_, class)| class);
        assert_eq!(class("pavucontrol"), Some("pavucontrol".into()));
        assert_eq!(class("/usr/bin/gnome-calendar -d"), Some("gnome-calendar".into()));
        assert_eq!(class("kitty --class nmtui nmtui"), Some("nmtui".into()));
        assert_eq!(class("terminal /usr/bin/nmtui -x"), Some("nmtui".into()));
        assert_eq!(class("terminal"), Some("terminal".into()));
        assert_eq!(class("  "), None);
    }

    #[test]
    fn every_terminal_has_its_own_way() {
        let line = |terminal: &str, class: Option<&str>| {
            in_terminal(terminal, class, &["top".into(), "-d1".into()]).join(" ")
        };
        let all = [
            ("kitty", "kitty --class top -e top -d1", "kitty -e top -d1"),
            ("/opt/ghostty", "/opt/ghostty --class=isle.top -e top -d1", "/opt/ghostty -e top -d1"),
            ("foot", "foot --app-id top top -d1", "foot top -d1"),
            ("wezterm", "wezterm start --class top -- top -d1", "wezterm start -- top -d1"),
            ("xterm", "xterm -e top -d1", "xterm -e top -d1"),
        ];
        for (terminal, with, without) in all {
            assert_eq!(line(terminal, Some("top")), with);
            assert_eq!(line(terminal, None), without);
        }
    }

    #[test]
    fn missing_programs_are_reported() {
        let err = run(&app(&["isle-no-such-binary"], false), &Config::default()).unwrap_err();
        assert_eq!(err.to_string(), "isle-no-such-binary is not installed");
        assert!(in_path("sh") && in_path("/bin/sh") && !in_path("/etc/passwd"));
    }

    #[test]
    fn started_programs_are_detached() {
        let out = std::env::temp_dir().join(format!("isle-run-{}", std::process::id()));
        let script = format!("ps -o sid= -p $$ > '{}'", out.display());
        run(&app(&["sh", "-c", &script], false), &Config::default()).unwrap();
        let mut sid = String::new();
        for _ in 0..100 {
            sid = std::fs::read_to_string(&out).unwrap_or_default();
            if !sid.trim().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::remove_file(&out).unwrap();
        let ours = rustix::process::getsid(None).unwrap();
        assert_ne!(sid.trim(), ours.as_raw_nonzero().to_string());
    }
}
