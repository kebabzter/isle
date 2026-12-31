//! The launcher: finding apps, PDFs and projects, ranking them, starting them.

mod apps;
mod history;
mod pdfs;
mod projects;
mod run;
mod search;

use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub use apps::scan as scan_apps;
pub use history::History;
pub use pdfs::scan as scan_pdfs;
pub use projects::{enter as enter_project, enter_pane, pane_of, scan as scan_projects};
pub use run::{in_path, run, tool};
pub use search::Launcher;

/// What the launcher lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Apps,
    Pdf,
    Projects,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Apps, Mode::Pdf, Mode::Projects];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Apps => "apps",
            Mode::Pdf => "pdf",
            Mode::Projects => "projects",
        }
    }

    pub fn parse(name: &str) -> Option<Mode> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// Some tabs further, around the end.
    pub fn turn(self, by: i32) -> Mode {
        Self::ALL[(self as i32 + by).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App { argv: Vec<String>, dir: Option<PathBuf>, terminal: bool },
    Pdf(PathBuf),
    Project(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Stable identity, used to remember how often it is launched.
    pub key: String,
    pub title: String,
    /// Shown dimmed on the right.
    pub detail: String,
    /// Extra words that match but are not shown.
    pub keywords: String,
    /// Unix time when it was last changed, if that says something about it.
    pub at: i64,
    /// Whether it is open already.
    pub open: bool,
    pub target: Target,
}

/// A path for display, with `~` for the home directory.
fn short_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => Path::new("~").join(rest).display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// When a file got here or was last changed, whichever is later. A download can
/// be older than the day it was downloaded.
fn touched_at(path: &Path) -> i64 {
    let Ok(meta) = fs::metadata(path) else { return 0 };
    let unix = |t: std::time::SystemTime| {
        t.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
    };
    meta.modified().map_or(0, unix).max(meta.created().map_or(0, unix))
}
