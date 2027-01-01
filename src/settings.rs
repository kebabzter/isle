//! Opens the settings in an editor.

use std::{
    env, fs,
    io::{IsTerminal, stdin},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
};

use anyhow::{Context, Result, bail};

use crate::{
    config::{self, Config},
    launch::{detach, in_path, in_terminal},
};

/// Editors to look for if the settings and `$EDITOR` name none.
const EDITORS: [&str; 7] = ["nvim", "vim", "hx", "micro", "nano", "emacs", "vi"];

pub fn edit() -> Result<()> {
    let file = config::path();
    create(&file)?;
    let (config, _) = Config::load();
    let mut line = editor(&config)?;
    line.push(file.to_string_lossy().into_owned());
    if stdin().is_terminal() {
        let error = Command::new(&line[0]).args(&line[1..]).exec();
        return Err(error).with_context(|| format!("cannot start {}", line[0]));
    }
    let line = in_terminal(&config.terminal, Some("isle-settings"), &line);
    detach(&line.iter().map(String::as_str).collect::<Vec<_>>(), &config.home)
}

/// Start with a file that has all settings in it.
pub fn create(file: &Path) -> Result<()> {
    if file.symlink_metadata().is_ok() {
        return Ok(());
    }
    let write = || {
        fs::create_dir_all(file.parent().unwrap_or(file))?;
        fs::write(file, config::EXAMPLE)
    };
    write().with_context(|| format!("cannot create {}", file.display()))
}

/// The command line of the editor.
fn editor(config: &Config) -> Result<Vec<String>> {
    let words = |line: &str| line.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let wanted = [Some(config.editor.clone()), env::var("VISUAL").ok(), env::var("EDITOR").ok()];
    let mut lines = wanted.iter().flatten().map(|line| words(line)).filter(|l| !l.is_empty());
    let found = EDITORS.iter().find(|e| in_path(e)).map(|e| words(e));
    match lines.find(|l| in_path(&l[0])).or(found) {
        Some(line) => Ok(line),
        None => bail!("no editor is installed. The settings are in {}", config::path().display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_settings_alone_that_are_there() {
        let dir = env::temp_dir().join(format!("isle-edit-{}", std::process::id()));
        let file = dir.join("isle/config.toml");
        create(&file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), config::EXAMPLE);
        fs::write(&file, "top = 1").unwrap();
        create(&file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "top = 1");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn takes_the_editor_from_the_settings_first() {
        let config = Config { editor: "sh -c".into(), ..Config::default() };
        assert_eq!(editor(&config).unwrap(), ["sh", "-c"]);
        let config = Config { editor: "no-such-editor".into(), ..Config::default() };
        assert!(editor(&config).is_ok_and(|e| e[0] != "no-such-editor"));
    }
}
