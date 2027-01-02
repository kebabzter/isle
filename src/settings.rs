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
    render::theme::Vibe,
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

/// Save another look, or the one that is not on now. The island applies it.
pub fn look(wanted: Option<Vibe>) -> Result<()> {
    let file = config::path();
    create(&file)?;
    let wanted = wanted.unwrap_or_else(|| Config::load().0.look.other());
    let text =
        fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
    let Some(new) = with_look(&text, wanted) else {
        bail!("cannot find the place for it. Set look in {}", file.display());
    };
    if new != text {
        fs::write(&file, new).with_context(|| format!("cannot write {}", file.display()))?;
    }
    println!("The look is {} now.", wanted.name());
    let written = config::written();
    for name in ["font", "lock_clock", "shine"].iter().filter(|name| written.contains_key(**name)) {
        println!("Your settings have a {name} of their own, so that stays.");
    }
    Ok(())
}

/// The settings with this look, and everything else as it was. Nothing if that
/// does not work out.
fn with_look(text: &str, look: Vibe) -> Option<String> {
    let set = format!("look = \"{}\"", look.name());
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let top = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let find = |name| lines[..top].iter().position(|l| config::key(l) == Some(name));
    let example = || lines[..top].iter().position(|l| l.starts_with("#look = "));
    if let Some(at) = find("look") {
        let note = lines[at].split_once('#').map(|(_, note)| format!(" #{note}"));
        lines[at] = set + &note.unwrap_or_default();
    } else if let Some(at) = example() {
        lines[at] = set;
    } else {
        lines.insert(find("theme").unwrap_or(0), set);
    }
    let new = lines.join("\n");
    // A file with mistakes is read without the lines that they are on.
    let read = |text: &str| {
        let (mut all, _) = Config::lenient::<toml::Table>("", text);
        (all.remove("look"), all)
    };
    let (found, rest) = read(&new);
    (found == Some(look.name().into()) && rest == read(text).1).then_some(new)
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
    fn changes_only_the_look() {
        let clean = |text| with_look(text, Vibe::Clean);
        for (text, expected) in [
            ("", "look = \"clean\"\n"),
            ("top = 1\ntheme = 'nord'\n", "top = 1\nlook = \"clean\"\ntheme = 'nord'\n"),
            ("look = 'terminal' # mine\ntop = 1", "look = \"clean\" # mine\ntop = 1"),
            ("# all\n#look = \"terminal\"\n[open]\n", "# all\nlook = \"clean\"\n[open]\n"),
            ("[open]\nmusic = 'x'", "look = \"clean\"\n[open]\nmusic = 'x'"),
            ("top = 'x'\nidle = 3", "look = \"clean\"\ntop = 'x'\nidle = 3"),
        ] {
            assert_eq!(clean(text).as_deref(), Some(expected));
        }
        // Here it would end up inside of a text.
        assert_eq!(clean("font = \"\"\"\n#look = \n\"\"\""), None);
        let (config, problems) = Config::parse(&clean(config::EXAMPLE).unwrap());
        assert!(config.look == Vibe::Clean && problems.is_empty());
    }

    #[test]
    fn takes_the_editor_from_the_settings_first() {
        let config = Config { editor: "sh -c".into(), ..Config::default() };
        assert_eq!(editor(&config).unwrap(), ["sh", "-c"]);
        let config = Config { editor: "no-such-editor".into(), ..Config::default() };
        assert!(editor(&config).is_ok_and(|e| e[0] != "no-such-editor"));
    }
}
