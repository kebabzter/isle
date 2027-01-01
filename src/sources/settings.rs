//! Tells when the settings were saved.

use std::{
    mem::MaybeUninit,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use super::{Tx, watch};
use crate::{
    config::{self, Config},
    state::Event,
};

/// Editors do not save all at once. Some write another file and rename it.
const SETTLE: Duration = Duration::from_millis(60);

pub fn start(tx: Tx) {
    let file = config::path();
    let mut known = std::fs::read(&file).ok();
    watch("settings", move || {
        loop {
            // Changes between reading and watching are not lost that way.
            let changed = Changes::of(&file)?;
            let text = std::fs::read(&file).ok();
            if text != known {
                known = text;
                let (config, problems) = Config::load();
                tx.send(Event::Settings(Box::new(config), problems))?;
            }
            changed.wait()?;
            thread::sleep(SETTLE);
        }
    });
}

struct Changes(rustix::fd::OwnedFd);

impl Changes {
    /// Watch the folder of the file, and the one that a link leads to. If there
    /// is none yet, watch for it.
    fn of(file: &Path) -> Result<Changes> {
        let fd = inotify::init(CreateFlags::CLOEXEC)?;
        let what = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::CREATE
            | WatchFlags::DELETE;
        for path in [Some(file.to_owned()), file.canonicalize().ok()].into_iter().flatten() {
            let dir = nearest(&path).context("there is no folder for the settings")?;
            inotify::add_watch(&fd, &dir, what)?;
        }
        Ok(Changes(fd))
    }

    fn wait(&self) -> Result<()> {
        let mut buf = [MaybeUninit::uninit(); 4096];
        inotify::Reader::new(&self.0, &mut buf).next()?;
        Ok(())
    }
}

/// The closest folder above a path that exists.
fn nearest(path: &Path) -> Option<PathBuf> {
    path.ancestors().skip(1).find(|dir| dir.is_dir()).map(Path::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, sync::mpsc};

    #[test]
    fn notices_changes_through_links_and_of_new_files() {
        let dir = std::env::temp_dir().join(format!("isle-settings-{}", std::process::id()));
        fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let file = dir.join("config/isle/config.toml");
        let notices = |change: &dyn Fn()| {
            let changes = Changes::of(&file).unwrap();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || tx.send(changes.wait().is_ok()));
            change();
            rx.recv_timeout(Duration::from_secs(5)) == Ok(true)
        };
        assert!(notices(&|| fs::create_dir_all(dir.join("config")).unwrap()));
        assert!(notices(&|| fs::create_dir_all(dir.join("config/isle")).unwrap()));
        let real = dir.join("dotfiles/isle.toml");
        fs::write(&real, "top = 1").unwrap();
        assert!(notices(&|| symlink(&real, &file).unwrap()));
        assert!(notices(&|| fs::write(&real, "top = 2").unwrap()), "behind the link");
        let replace = || {
            fs::write(dir.join("dotfiles/new"), "top = 3").unwrap();
            fs::rename(dir.join("dotfiles/new"), &real).unwrap();
        };
        assert!(notices(&replace), "as editors do it");
        fs::remove_dir_all(dir).unwrap();
    }
}
