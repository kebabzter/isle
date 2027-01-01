//! Looks for a newer version, and installs it the way `install.sh` does. Nothing
//! here runs by itself.

use std::{
    fmt,
    io::{BufRead, IsTerminal, stdin},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

use crate::{
    config::Config,
    launch::{detach, in_path, in_terminal, this},
};

const REPO: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version([u32; 3]);

impl Version {
    /// Only numbers, as it becomes part of an address.
    fn parse(text: &str) -> Option<Version> {
        let parts: Option<Vec<u32>> = text.split('.').map(|part| part.parse().ok()).collect();
        Some(Version(parts?.try_into().ok()?))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// Update isle. In a terminal of its own, what it says should stay for a while.
pub fn run(wait: bool) -> Result<()> {
    if !wait && !stdin().is_terminal() {
        let (config, _) = Config::load();
        let line = [this(), "update".into(), "--wait".into()];
        let line = in_terminal(&config.terminal, Some("isle-update"), &line);
        return detach(&line.iter().map(String::as_str).collect::<Vec<_>>(), &config.home);
    }
    let done = update();
    if wait {
        if let Err(e) = &done {
            eprintln!("isle: {e:#}");
        }
        println!("\nPress Enter to close this.");
        let _ = stdin().lock().read_line(&mut String::new());
        return Ok(());
    }
    done
}

fn update() -> Result<()> {
    let now = Version::parse(env!("CARGO_PKG_VERSION")).context("isle has an odd version")?;
    let newest = newest()?;
    if newest <= now {
        println!("isle {now} is the newest version.");
        return Ok(());
    }
    println!("isle {newest} is out, and this is {now}.\n");
    let isle = this();
    let prefix = prefix(&isle)?;
    let raw = REPO.replace("github.com", "raw.githubusercontent.com");
    let script = curl(&[&format!("{raw}/v{newest}/install.sh")])?;
    let mut install = Command::new("sh");
    install.args(["-c", &script, "install.sh"]);
    if let Some(prefix) = prefix {
        install.env("PREFIX", prefix);
    }
    if !install.status().context("cannot start sh")?.success() {
        bail!("the update did not work, so {now} stays");
    }
    Ok(())
}

/// Where to install it, if that is not for pacman to know.
fn prefix(isle: &str) -> Result<Option<&Path>> {
    if isle == "/usr/bin/isle" && in_path("pacman") {
        return Ok(None);
    }
    let dir = Path::new(isle).parent().filter(|dir| dir.ends_with("bin"));
    match dir.and_then(Path::parent) {
        Some(prefix) => Ok(Some(prefix)),
        None => bail!("{isle} was built on this computer. Build the new one to update it"),
    }
}

/// The address of the newest release ends with its version.
fn newest() -> Result<Version> {
    let latest = format!("{REPO}/releases/latest");
    let address =
        curl(&["--head", "--output", "/dev/null", "--write-out", "%{url_effective}", &latest])?;
    version_in(&address).with_context(|| format!("there is no version in {address}"))
}

fn version_in(address: &str) -> Option<Version> {
    Version::parse(address.trim().rsplit_once("/tag/v")?.1)
}

fn curl(args: &[&str]) -> Result<String> {
    let mut curl = Command::new("curl");
    curl.args(["-fsSL", "--proto", "=https", "--connect-timeout", "10", "--max-time", "60"]);
    let out = curl.args(args).stdin(Stdio::null()).output().context("this needs curl")?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!("GitHub does not answer. {}", why.trim());
    }
    Ok(String::from_utf8(out.stdout)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_version_in_the_address() {
        let at = |end: &str| version_in(&format!("{REPO}/releases{end}"));
        assert_eq!(at("/tag/v0.10.2"), Some(Version([0, 10, 2])));
        assert!(at("/tag/v0.10.2") > at("/tag/v0.9.12"));
        assert_eq!(at("/tag/v0.10.2").unwrap().to_string(), "0.10.2");
        // Without any release, and with what no address should have.
        for end in ["", "/tag/v1.2", "/tag/v1.2.3.4", "/tag/v1.2.3/../x", "/tag/v1.2.x"] {
            assert_eq!(at(end), None, "{end}");
        }
    }

    #[test]
    fn stays_where_it_is() {
        let home = prefix("/home/me/.local/bin/isle").unwrap();
        assert_eq!(home, Some(Path::new("/home/me/.local")));
        assert_eq!(prefix("/usr/local/bin/isle").unwrap(), Some(Path::new("/usr/local")));
        for built in ["/home/me/isle/target/release/isle", "isle"] {
            assert!(prefix(built).is_err(), "{built}");
        }
    }
}
