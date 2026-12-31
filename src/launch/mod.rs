//! The launcher: finding apps and PDFs, ranking them, starting them.

mod apps;
mod history;
mod pdfs;
mod run;
mod search;

use std::path::PathBuf;

pub use apps::scan as scan_apps;
pub use history::History;
pub use pdfs::scan as scan_pdfs;
pub use run::run;
pub use search::Launcher;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Apps,
    Pdf,
}

impl Mode {
    pub fn other(self) -> Mode {
        match self {
            Mode::Apps => Mode::Pdf,
            Mode::Pdf => Mode::Apps,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App { argv: Vec<String>, dir: Option<PathBuf>, terminal: bool },
    Pdf(PathBuf),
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
    pub target: Target,
}
