//! Open windows, for the launcher to go to.

use super::{Entry, Target};

/// An open window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Where it is, as in `kitty on 3`.
    pub place: String,
}

/// `org.pulseaudio.pavucontrol` belongs to `pavucontrol`, and
/// `org.gnome.Calendar` to `gnome-calendar`.
pub fn belongs(class: &str, program: &str) -> bool {
    let plain = |name: &str| name.to_lowercase().replace('-', ".");
    let (class, program) = (plain(class), plain(program));
    !program.is_empty() && (class == program || class.ends_with(&format!(".{program}")))
}

/// Mark the apps that are open, and add the windows for those who look for one
/// by its title. They come in the order in which they were used last.
pub fn add(apps: &mut Vec<Entry>, mut windows: Vec<Window>) {
    // Some give the class of another app, as the repair tool of a game does
    // with that of the game. Only the first one goes by it.
    let mut classes: Vec<String> = Vec::new();
    for app in apps.iter_mut() {
        let class = app.names.first().cloned().unwrap_or_default().to_lowercase();
        let taken = !class.is_empty() && classes.contains(&class);
        classes.push(class);
        let names = &app.names[taken as usize..];
        let own = |w: &Window| names.iter().any(|name| belongs(&w.class, name));
        for window in windows.iter_mut().filter(|w| own(w)) {
            app.window.get_or_insert_with(|| window.address.clone());
            // As in `Rust docs — Zen Browser`, which the list tells anyway.
            let between = [" - ", " – ", " — ", " | ", " · "];
            let named = window.title.strip_suffix(&app.title);
            let rest = named.and_then(|t| between.iter().find_map(|b| t.strip_suffix(b)));
            if let Some(rest) = rest.filter(|rest| !rest.is_empty()) {
                window.title = rest.to_owned();
            }
        }
        app.open = app.window.is_some();
    }
    let listed: Vec<(Option<String>, String)> =
        apps.iter().map(|app| (app.window.clone(), app.title.to_lowercase())).collect();
    apps.extend(windows.into_iter().filter_map(|w| {
        // That one is there already, as an app.
        let known = listed.contains(&(Some(w.address.clone()), w.title.to_lowercase()));
        (!known && !w.title.is_empty()).then(|| Entry {
            key: format!("window:{}", w.address),
            title: w.title,
            detail: w.place,
            keywords: w.class,
            open: true,
            quiet: true,
            window: Some(w.address),
            target: Target::Window,
            ..Entry::default()
        })
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_recognised_by_their_windows() {
        assert!(belongs("org.pulseaudio.pavucontrol", "pavucontrol"));
        assert!(belongs("org.gnome.Calendar", "gnome-calendar"));
        assert!(belongs("Spotify", "spotify"));
        assert!(!belongs("notspotify", "spotify"));
        assert!(!belongs("kitty", ""));
    }

    #[test]
    fn windows_join_the_apps() {
        let app = |title: &str, name: &str| Entry {
            title: title.into(),
            names: vec![name.into(), title.into()],
            ..Entry::default()
        };
        let window = |address: &str, class: &str, title: &str| Window {
            address: address.into(),
            class: class.into(),
            title: title.into(),
            place: format!("{class} on 3"),
        };
        let mut apps = vec![
            app("Zen Browser", "zen"),
            app("Files", "org.gnome.Nautilus"),
            app("Zen Repair", "zen"),
            app("kitty", "kitty"),
        ];
        add(
            &mut apps,
            vec![
                window("0xa", "zen", "Rust docs — Zen Browser"),
                window("0xb", "zen", "Mail"),
                window("0xc", "spotify", ""),
                window("0xe", "zen", "Zen Browser"),
                window("0xd", "kitty", "files"),
                window("0xf", "kitty", "~/dev/kitty"),
            ],
        );
        assert_eq!((apps[0].window.as_deref(), apps[0].open), (Some("0xa"), true));
        assert_eq!((apps[1].window.as_deref(), apps[1].open), (None, false));
        assert_eq!((apps[2].open, apps[3].open), (false, true));
        let rest: Vec<_> = apps[4..].iter().map(|e| (&*e.title, &*e.detail)).collect();
        assert_eq!(
            rest,
            [
                ("Rust docs", "zen on 3"),
                ("Mail", "zen on 3"),
                // Not the window that the app leads to.
                ("Zen Browser", "zen on 3"),
                ("files", "kitty on 3"),
                ("~/dev/kitty", "kitty on 3"),
            ]
        );
    }
}
