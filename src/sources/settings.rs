//! Tells when the settings were saved.

use std::{
    fs,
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
    let files = [config::path(), config::colors_path()];
    let mut known = read(&files);
    watch("settings", move || {
        follow(&files, &mut known, || {
            let (config, problems) = Config::load();
            Ok(tx.send(Event::Settings(Box::new(config), problems))?)
        })
    });
}

/// What is in each file, if it is there.
type Known = Vec<Option<Vec<u8>>>;

fn read(files: &[PathBuf]) -> Known {
    files.iter().map(|file| fs::read(file).ok()).collect()
}

/// Call `then` whenever one of the files has become another one.
fn follow(files: &[PathBuf], known: &mut Known, then: impl Fn() -> Result<()>) -> Result<()> {
    loop {
        // Changes between reading and watching are not lost that way.
        let changed = Changes::of(files)?;
        let found = read(files);
        if found != *known {
            *known = found;
            then()?;
        }
        changed.wait()?;
        thread::sleep(SETTLE);
    }
}

struct Changes(rustix::fd::OwnedFd);

impl Changes {
    /// Watch the folder of each file, and the one that a link leads to. If there
    /// is none yet, watch for it.
    fn of(files: &[PathBuf]) -> Result<Changes> {
        let fd = inotify::init(CreateFlags::CLOEXEC)?;
        let what = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::CREATE
            | WatchFlags::DELETE;
        // A program may not have made the file behind a link yet.
        let missing = |file: &PathBuf| Some(file.parent()?.join(file.read_link().ok()?));
        let behind = files.iter().filter_map(|f| f.canonicalize().ok().or_else(|| missing(f)));
        for path in files.iter().cloned().chain(behind) {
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
    use std::{os::unix::fs::symlink, sync::mpsc};

    #[test]
    fn notices_changes_through_links_and_of_new_files() {
        let dir = std::env::temp_dir().join(format!("isle-settings-{}", std::process::id()));
        fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let file = dir.join("config/isle/config.toml");
        let files = [file.clone(), dir.join("config/isle/colors.toml")];
        let notices = |change: &dyn Fn()| {
            let changes = Changes::of(&files).unwrap();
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
        // The link is there first, then the folder behind it, and then the file.
        let cache = dir.join("cache/wal");
        fs::create_dir_all(dir.join("cache")).unwrap();
        assert!(notices(&|| symlink(cache.join("isle.toml"), &files[1]).unwrap()));
        assert!(notices(&|| fs::create_dir(&cache).unwrap()));
        assert!(notices(&|| fs::write(cache.join("isle.toml"), "base = 1").unwrap()));
        assert!(notices(&|| fs::write(cache.join("isle.toml"), "base = 2").unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_both_files_once_for_each_change() {
        let dir = std::env::temp_dir().join(format!("isle-both-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let files = ["config.toml", "colors.toml"].map(|name| dir.join(name));
        let (tx, rx) = mpsc::channel();
        let (watched, mut known) = (files.clone(), read(&files));
        thread::spawn(move || follow(&watched, &mut known, || Ok(tx.send(())?)));
        // It has to be there before the first change.
        thread::sleep(4 * SETTLE);
        let times = |change: &dyn Fn()| {
            change();
            let soon = Duration::from_secs(5);
            let first = rx.recv_timeout(soon).is_ok() as usize;
            first + rx.recv_timeout(4 * SETTLE).is_ok() as usize
        };
        assert_eq!(times(&|| fs::write(&files[1], "base = '#000000'").unwrap()), 1);
        let both = || files.iter().for_each(|file| fs::write(file, "# both").unwrap());
        assert_eq!(times(&both), 1);
        // The same once more is no news.
        both();
        assert!(rx.recv_timeout(4 * SETTLE).is_err());
        assert_eq!(times(&|| fs::remove_file(&files[1]).unwrap()), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
