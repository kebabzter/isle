//! Looks for a newer version, and installs it the way `install.sh` does. The island
//! looks once a day, and only tells about it.

use std::{
    fmt, fs,
    io::{BufRead, IsTerminal, stdin},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

use crate::{
    config::Config,
    launch::{detach, in_path, in_terminal, this},
    notes::Note,
};

const REPO: &str = env!("CARGO_PKG_REPOSITORY");
/// Marks the notification about a newer version, in place of a desktop entry.
const ENTRY: &str = "isle-update";
/// Seconds between two looks.
const DAY: i64 = 24 * 3600;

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
        return in_window(&Config::load().0);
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

/// Update isle in a new terminal.
pub fn in_window(config: &Config) -> Result<()> {
    let line = [this(), "update".into(), "--wait".into()];
    let line = in_terminal(&config.terminal, Some("isle-update"), &line);
    detach(&line.iter().map(String::as_str).collect::<Vec<_>>(), &config.home)
}

/// The notification about a newer version, if there is one that nobody was told
/// about. `file` keeps when this looked last, and the version it told about.
pub fn news(file: &Path, unix: i64) -> Result<Option<Note>> {
    let known = Known::parse(&fs::read_to_string(file).unwrap_or_default());
    // Whoever builds it knows better where the next one comes from.
    if !known.is_due(unix) || prefix(&this()).is_err() {
        return Ok(None);
    }
    let newest = newest()?;
    fs::create_dir_all(file.parent().unwrap_or(file))?;
    fs::write(file, format!("{unix} {newest}\n"))?;
    let is_news = newest > current()? && known.told.is_none_or(|told| newest > told);
    Ok(is_news.then(|| note(newest)))
}

/// The notification for a view with sample data.
pub fn sample() -> Note {
    note(Version([9, 0, 0]))
}

fn note(newest: Version) -> Note {
    Note {
        app: "isle".into(),
        title: format!("isle {newest} is out"),
        body: "Open this to update.".into(),
        default: true,
        entry: ENTRY.into(),
        ..Note::default()
    }
}

/// Whether this is the notification from here.
pub fn is_news(note: &Note) -> bool {
    note.entry == ENTRY
}

/// Whether it is about a version that is installed by now.
pub fn is_old_news(note: &Note) -> bool {
    let version = note.title.split(' ').nth(1).and_then(Version::parse);
    is_news(note) && version <= current().ok()
}

/// What is known from the last look.
struct Known {
    at: i64,
    told: Option<Version>,
}

impl Known {
    fn parse(text: &str) -> Known {
        let mut words = text.split_whitespace();
        let at = words.next().and_then(|at| at.parse().ok()).unwrap_or(0);
        Known { at, told: words.next().and_then(Version::parse) }
    }

    /// Also if somebody set the clock back.
    fn is_due(&self, unix: i64) -> bool {
        !(self.at..self.at.saturating_add(DAY)).contains(&unix)
    }
}

fn current() -> Result<Version> {
    Version::parse(env!("CARGO_PKG_VERSION")).context("isle has an odd version")
}

fn update() -> Result<()> {
    let now = current()?;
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
    fn looks_once_a_day() {
        let known = Known::parse("1000000 0.7.0\n");
        assert_eq!(known.told, Some(Version([0, 7, 0])));
        assert!(!known.is_due(1_000_000) && !known.is_due(1_000_000 + DAY - 1));
        assert!(known.is_due(1_000_000 + DAY));
        assert!(known.is_due(999_999), "the clock was wrong before");
        for nothing in ["", "what is this"] {
            let known = Known::parse(nothing);
            assert!(known.is_due(1_798_752_125) && known.told.is_none(), "{nothing}");
        }
    }

    #[test]
    fn forgets_the_news_once_it_is_installed() {
        let Version([major, minor, patch]) = current().unwrap();
        assert!(is_old_news(&note(Version([major, minor, patch]))));
        assert!(!is_old_news(&note(Version([major, minor, patch + 1]))));
        let other = Note { title: "isle 0.0.1 is out".into(), ..Note::default() };
        assert!(!is_old_news(&other));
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
