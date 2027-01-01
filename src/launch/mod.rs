//! The launcher: finding apps, windows, PDFs, projects and copied texts, ranking
//! them, opening them.

mod apps;
mod calc;
mod clips;
mod commands;
mod history;
mod pdfs;
mod projects;
mod run;
mod search;
mod windows;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

pub use apps::{browsers, scan as scan_apps};
pub use clips::Clips;
pub use commands::{commands, modes};
pub use history::History;
pub use pdfs::scan as scan_pdfs;
pub use projects::{enter as enter_project, enter_pane, pane_of, scan as scan_projects};
pub use run::{detach, in_path, in_terminal, run, this, tool};
pub use search::Launcher;
pub use windows::{Window, add as add_windows, belongs};

/// What the launcher lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Apps,
    Pdf,
    Projects,
    Clipboard,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Apps, Mode::Pdf, Mode::Projects, Mode::Clipboard];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Apps => "apps",
            Mode::Pdf => "pdfs",
            Mode::Projects => "projects",
            Mode::Clipboard => "clipboard",
        }
    }

    /// The mode for a command. That of the PDFs has one of them, as its setting.
    pub fn parse(name: &str) -> Option<Mode> {
        Self::ALL.into_iter().find(|m| m.name() == name || (*m == Mode::Pdf && name == "pdf"))
    }

    /// Some tabs further, around the end.
    pub fn turn(self, by: i32) -> Mode {
        Self::ALL[(self as i32 + by).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App {
        argv: Vec<String>,
        dir: Option<PathBuf>,
        terminal: bool,
    },
    Pdf(PathBuf),
    Project(PathBuf),
    /// Only its window.
    Window,
    /// Text for the clipboard.
    Copy(Arc<str>),
    /// A line for the shell. `ask` is for those that cannot be taken back.
    Command {
        line: String,
        ask: bool,
    },
    /// Requests for Hyprland, of which the first that works counts.
    Hyprland(Vec<String>),
}

impl Default for Target {
    fn default() -> Self {
        Target::App { argv: Vec::new(), dir: None, terminal: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// Only listed for those who type something.
    pub quiet: bool,
    /// What the windows of an app are called.
    pub names: Vec<String>,
    /// The address of its window, if it has one.
    pub window: Option<String>,
    pub target: Target,
}

impl Entry {
    /// Whether it takes a second key press, as there is no way back.
    pub fn asks(&self) -> bool {
        match &self.target {
            Target::Command { ask, .. } => *ask,
            Target::Hyprland(_) => self.key.starts_with("command:"),
            _ => false,
        }
    }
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
