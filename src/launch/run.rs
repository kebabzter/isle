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
    let runnable = |p: &Path| {
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if bin.contains('/') {
        return runnable(Path::new(bin));
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|dir| runnable(&dir.join(bin)))
}

fn command_line(entry: &Entry, config: &Config) -> Vec<String> {
    match &entry.target {
        Target::App { argv, terminal: true, .. } => {
            let mut full = vec![config.terminal.clone(), "-e".into()];
            full.extend(argv.iter().cloned());
            full
        }
        Target::App { argv, .. } => argv.clone(),
        Target::Pdf(path) => {
            vec![config.pdf_viewer.clone(), path.to_string_lossy().into_owned()]
        }
    }
}

/// Start an entry in its own session, so it outlives the island.
pub fn run(entry: &Entry, config: &Config) -> Result<()> {
    let argv = command_line(entry, config);
    let bin = argv.first().context("empty command")?;
    if !in_path(bin) {
        bail!("{bin} is not installed");
    }
    let mut cmd = Command::new("setsid");
    cmd.arg("--fork").args(&argv);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let dir = match &entry.target {
        Target::App { dir: Some(dir), .. } if dir.is_dir() => dir.clone(),
        _ => config.home.clone(),
    };
    // `setsid --fork` returns at once, so waiting for it leaves no zombie.
    let status = cmd.current_dir(dir).status().context("cannot run setsid")?;
    if !status.success() {
        bail!("could not start {bin}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(argv: &[&str], terminal: bool) -> Entry {
        Entry {
            key: String::new(),
            title: String::new(),
            detail: String::new(),
            keywords: String::new(),
            target: Target::App {
                argv: argv.iter().map(|s| s.to_string()).collect(),
                dir: None,
                terminal,
            },
        }
    }

    #[test]
    fn wraps_terminal_apps_and_opens_pdfs() {
        let config = Config::default();
        assert_eq!(command_line(&app(&["htop"], true), &config), ["kitty", "-e", "htop"]);
        assert_eq!(command_line(&app(&["zen", "-P"], false), &config), ["zen", "-P"]);
        let pdf = Entry { target: Target::Pdf("/a b/c.pdf".into()), ..app(&[], false) };
        assert_eq!(command_line(&pdf, &config), ["zathura", "/a b/c.pdf"]);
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
