use std::{collections::HashSet, iter::once, path::PathBuf};

use freedesktop_desktop_entry::{DesktopEntry, Iter, default_paths, get_languages_from_env};

use super::{Entry, Target, run::in_path};

/// All launchable applications, sorted by name.
pub fn scan() -> Vec<Entry> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    scan_dirs(default_paths(), &get_languages_from_env(), &desktop)
}

/// Directories come in order of priority: the first entry with an id wins,
/// even if it only exists to hide a later one.
fn scan_dirs(dirs: impl Iterator<Item = PathBuf>, locales: &[String], desktop: &str) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        for entry in Iter::new(once(dir)).entries(Some(locales)) {
            if seen.insert(entry.id().to_owned()) {
                found.extend(convert(&entry, locales, desktop));
            }
        }
    }
    found.sort_by_cached_key(|e| e.title.to_lowercase());
    found
}

/// What the windows of apps that open web links are called.
pub fn browsers() -> Vec<String> {
    let opens_links = |e: &DesktopEntry| {
        e.mime_type().is_some_and(|types| types.contains(&"x-scheme-handler/http"))
    };
    let mut names = Vec::new();
    for e in Iter::new(default_paths()).entries(None::<&[&str]>).filter(opens_links) {
        names.extend(e.startup_wm_class().map(str::to_owned));
        names.push(e.id().to_owned());
    }
    names
}

fn convert(e: &DesktopEntry, locales: &[String], desktop: &str) -> Option<Entry> {
    let ours = |names: Vec<&str>| {
        names.iter().any(|n| desktop.split(':').any(|d| d.eq_ignore_ascii_case(n)))
    };
    if e.type_() != Some("Application")
        || e.no_display()
        || e.hidden()
        || e.only_show_in().is_some_and(|names| !ours(names))
        || e.not_show_in().is_some_and(ours)
        || e.try_exec().is_some_and(|bin| !in_path(bin))
    {
        return None;
    }
    let title = e.name(locales)?.into_owned();
    let generic = e.generic_name(locales).map(|s| s.into_owned()).unwrap_or_default();
    let argv = strip_codes(e.parse_exec().ok()?);
    let program = argv.first().and_then(|a| a.rsplit('/').next()).unwrap_or_default().to_owned();
    // In a terminal, the window is that of the terminal.
    let names = match e.terminal() {
        true => Vec::new(),
        false => {
            let class = e.startup_wm_class().unwrap_or_default().to_owned();
            // With arguments it can be something else, as in `steam steam://run/440`.
            let alone = if argv.len() == 1 { program.clone() } else { String::new() };
            vec![class, e.id().to_owned(), alone]
        }
    };
    let mut keywords: Vec<String> =
        e.keywords(locales).unwrap_or_default().iter().map(|k| k.to_string()).collect();
    keywords.push(e.id().to_owned());
    keywords.push(program);
    Some(Entry {
        key: format!("app:{}", e.id()),
        detail: if generic.eq_ignore_ascii_case(&title) { String::new() } else { generic },
        title,
        keywords: keywords.join(" "),
        names,
        target: Target::App {
            argv,
            dir: e.path().filter(|p| !p.is_empty()).map(PathBuf::from),
            terminal: e.terminal(),
        },
        ..Entry::default()
    })
}

/// Drop field codes such as `%u` that are part of a larger argument, as in
/// Spotify's `--uri=%u`. The parser only handles those that stand alone.
fn strip_codes(argv: Vec<String>) -> Vec<String> {
    let strip = |arg: String| {
        let mut out = String::new();
        let mut chars = arg.chars();
        let mut dropped = false;
        while let Some(c) = chars.next() {
            match (c, c == '%') {
                (_, false) => out.push(c),
                _ => match chars.next() {
                    Some('%') => out.push('%'),
                    Some(code) if "fFuUdDnNickvm".contains(code) => dropped = true,
                    other => out.extend(once('%').chain(other)),
                },
            }
        }
        // An option without its value is worse than none.
        (!(dropped && (out.is_empty() || out.ends_with('=')))).then_some(out)
    };
    argv.into_iter().filter_map(strip).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn write(dir: &Path, name: &str, body: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), format!("[Desktop Entry]\nType=Application\n{body}\n")).unwrap();
    }

    #[test]
    fn reads_filters_and_overrides_entries() {
        let tmp = std::env::temp_dir().join(format!("isle-apps-{}", std::process::id()));
        let (user, system) = (tmp.join("user"), tmp.join("system"));
        write(&system, "a.desktop", "Name=Alpha\nGenericName=Editor\nExec=/usr/bin/alpha --new %U");
        write(&system, "b.desktop", "Name=Beta\nExec=beta\nNoDisplay=true");
        write(&system, "c.desktop", "Name=Gamma\nExec=gamma\nOnlyShowIn=GNOME;");
        write(&system, "d.desktop", "Name=Delta\nExec=delta\nNotShowIn=Hyprland;");
        write(&system, "e.desktop", "Name=Epsilon\nExec=epsilon\nTryExec=isle-no-such-binary");
        write(&system, "f.desktop", "Name=Zeta\nExec=zeta");
        write(&system, "g.desktop", "Name=htop\nExec=sh -c \"a b\"\nTerminal=true\nPath=/tmp");
        write(&user, "f.desktop", "Name=Zeta\nExec=zeta\nHidden=true");
        let found = scan_dirs([user, system].into_iter(), &[], "Hyprland");
        fs::remove_dir_all(&tmp).unwrap();

        let titles: Vec<_> = found.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Alpha", "htop"]);
        assert_eq!(found[0].detail, "Editor");
        assert_eq!(
            found[0].target,
            Target::App {
                argv: vec!["/usr/bin/alpha".into(), "--new".into()],
                dir: None,
                terminal: false
            }
        );
        assert_eq!(
            found[1].target,
            Target::App {
                argv: vec!["sh".into(), "-c".into(), "a b".into()],
                dir: Some("/tmp".into()),
                terminal: true
            }
        );
    }

    #[test]
    fn field_codes_inside_arguments_are_dropped() {
        let strip = |args: &[&str]| strip_codes(args.iter().map(|a| a.to_string()).collect());
        assert_eq!(strip(&["spotify", "--uri=%u"]), ["spotify"]);
        assert_eq!(strip(&["sh", "-c", "date +%%H", "50%"]), ["sh", "-c", "date +%H", "50%"]);
        assert_eq!(strip(&["x", "--name=%c-1"]), ["x", "--name=-1"]);
    }
}
