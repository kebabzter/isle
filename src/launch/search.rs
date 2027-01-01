use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

use super::{Entry, History, Mode, Target, calc};
use crate::typo;

/// Results visible at once.
pub const PAGE: usize = 9;
/// A second press sooner than this was no answer to the question.
const THINK: Duration = Duration::from_millis(600);
/// Windows and commands give way to apps that match about as well.
const QUIET: f64 = 15.0;
/// What a mistake costs, which is more than habit can make up for.
const MISTAKE: f64 = 100.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// In the list. `None` is the result of the sum that was typed.
    index: Option<usize>,
    /// Characters of the title that matched.
    pub matched: Vec<u32>,
}

/// One key press: what it typed, and what it types on a US layout.
#[derive(Clone, Debug)]
struct Stroke {
    text: String,
    us: String,
}

pub struct Launcher {
    mode: Mode,
    /// Entries of each mode.
    lists: [Vec<Entry>; Mode::ALL.len()],
    strokes: Vec<Stroke>,
    found: Vec<Found>,
    sum: Option<Entry>,
    selected: usize,
    /// Whether the selection was moved since the last search.
    moved: bool,
    /// When the selected entry asked whether it is meant.
    asked: Option<Instant>,
    top: usize,
    history: History,
    now: i64,
    matcher: Matcher,
}

impl std::fmt::Debug for Launcher {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Launcher({:?}, {:?})", self.mode, self.query())
    }
}

impl Launcher {
    pub fn new(history: History) -> Self {
        let mut config = Config::DEFAULT;
        config.prefer_prefix = true;
        Launcher {
            mode: Mode::Apps,
            lists: Default::default(),
            strokes: Vec::new(),
            found: Vec::new(),
            sum: None,
            selected: 0,
            moved: false,
            asked: None,
            top: 0,
            history,
            now: 0,
            matcher: Matcher::new(config),
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn query(&self) -> String {
        self.strokes.iter().map(|s| s.text.as_str()).collect()
    }

    fn entries(&self) -> &[Entry] {
        &self.lists[self.mode as usize]
    }

    fn entry(&self, found: &Found) -> &Entry {
        let listed = found.index.map(|at| &self.entries()[at]);
        listed.or(self.sum.as_ref()).expect("a sum has a result")
    }

    pub fn total(&self) -> usize {
        self.entries().iter().filter(|e| !e.quiet).count().max(self.found.len())
    }

    pub fn matches(&self) -> usize {
        self.found.len()
    }

    /// The visible results, and whether each is selected.
    pub fn page(&self) -> impl Iterator<Item = (usize, &Entry, &Found, bool)> {
        (self.top..self.found.len())
            .take(PAGE)
            .map(move |i| (i, self.entry(&self.found[i]), &self.found[i], i == self.selected))
    }

    pub fn set_now(&mut self, unix: i64) {
        self.now = unix;
    }

    pub fn set_entries(&mut self, mode: Mode, entries: Vec<Entry>) {
        // Results point into the old list, so read the selection first.
        let key = self.selected().filter(|_| self.moved).map(|e| e.key.clone());
        let slot = &mut self.lists[mode as usize];
        if *slot == entries {
            return;
        }
        *slot = entries;
        if mode != self.mode {
            return;
        }
        self.refresh();
        let same = |f: &Found| Some(&self.entry(f).key) == key.as_ref();
        if let Some(at) = self.found.iter().position(same) {
            self.select(at);
        }
    }

    pub fn open(&mut self, mode: Mode) {
        self.mode = mode;
        self.strokes.clear();
        self.refresh();
    }

    /// Change mode but keep the query.
    pub fn switch(&mut self, mode: Mode) {
        self.mode = mode;
        self.refresh();
    }

    pub fn insert(&mut self, text: &str, us: Option<char>) {
        if text.chars().any(char::is_control) || text.is_empty() {
            return;
        }
        let us = us.map_or_else(|| text.to_owned(), String::from);
        self.strokes.push(Stroke { text: text.to_owned(), us });
        self.refresh();
    }

    pub fn backspace(&mut self) {
        self.strokes.pop();
        self.refresh();
    }

    pub fn delete_word(&mut self) {
        let blank = |s: &Stroke| s.text.trim().is_empty();
        while self.strokes.last().is_some_and(blank) {
            self.strokes.pop();
        }
        while self.strokes.last().is_some_and(|s| !blank(s)) {
            self.strokes.pop();
        }
        self.refresh();
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
        self.refresh();
    }

    /// Move the selection, wrapping around at the ends.
    pub fn step(&mut self, by: i32) {
        if !self.found.is_empty() {
            let len = self.found.len() as i32;
            self.select((self.selected as i32 + by).rem_euclid(len) as usize);
        }
    }

    /// Move the selection by pages, stopping at the ends.
    pub fn step_page(&mut self, by: i32) {
        self.scroll(by * PAGE as i32);
    }

    /// Move the selection, stopping at the ends.
    pub fn scroll(&mut self, by: i32) {
        if !self.found.is_empty() {
            let last = self.found.len() as i32 - 1;
            self.select((self.selected as i32 + by).clamp(0, last) as usize);
        }
    }

    pub fn select(&mut self, at: usize) {
        self.moved = true;
        let at = at.min(self.found.len().saturating_sub(1));
        if at != self.selected {
            self.asked = None;
        }
        self.selected = at;
        self.top = self.top.clamp((self.selected + 1).saturating_sub(PAGE), self.selected);
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.found.get(self.selected).map(|f| self.entry(f))
    }

    /// Whether the selected entry may start. Those without a way back ask
    /// first, and may when they are picked once more.
    pub fn confirm(&mut self, now: Instant) -> bool {
        if !self.selected().is_some_and(Entry::asks) {
            return true;
        }
        let asked = *self.asked.get_or_insert(now);
        now.saturating_duration_since(asked) >= THINK
    }

    pub fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Take out the selected entry. The next one moves into its place.
    pub fn remove(&mut self) -> Option<Entry> {
        let index = self.found.get(self.selected)?.index?;
        let (at, top) = (self.selected, self.top);
        let entry = self.lists[self.mode as usize].remove(index);
        self.refresh();
        self.top = top.min(self.found.len().saturating_sub(PAGE));
        self.select(at);
        Some(entry)
    }

    pub fn record(&mut self, key: &str) {
        self.history.record(key, self.now);
    }

    fn refresh(&mut self) {
        let typed = self.query();
        let us: String = self.strokes.iter().map(|s| s.us.as_str()).collect();
        // `sqrt` typed in the Bulgarian layout is still a root.
        let latin = |s: &Stroke| match s.text.as_str() {
            "€" if s.us == "6" => "^".to_owned(),
            t if !t.is_ascii() && t.chars().all(char::is_alphabetic) => s.us.clone(),
            t => t.to_owned(),
        };
        let latin = || calc::answer(&self.strokes.iter().map(latin).collect::<String>());
        let result = calc::answer(&typed).or_else(latin).filter(|_| self.mode == Mode::Apps);
        self.sum = result.map(|result| Entry {
            title: format!("= {result}"),
            detail: "enter copies".into(),
            target: Target::Copy(Arc::from(result)),
            ..Entry::default()
        });
        let entries = &self.lists[self.mode as usize];
        let mut scored: Vec<(f64, Found)> = Vec::new();
        let queries: Vec<Query> = match (typed.trim(), us.trim()) {
            ("", _) => Vec::new(),
            (typed, us) if typed == us => vec![Query::new(typed)],
            (typed, us) => vec![Query::new(typed), Query::new(us)],
        };
        // Habit breaks near ties but cannot outrank a much better match.
        let habit = |entry: &Entry| {
            let used = self.history.weight(&entry.key, self.now);
            let quiet = if entry.quiet { QUIET } else { 0.0 };
            40.0 * (1.0 - 0.5f64.powf(used / 2.0)) - quiet
        };
        for (index, entry) in entries.iter().enumerate() {
            let index = Some(index);
            if queries.is_empty() {
                if entry.quiet {
                    continue;
                }
                // Apps are a habit. Files and projects matter while they are
                // new, or were just opened.
                let rank = match self.mode {
                    Mode::Apps => self.history.weight(&entry.key, self.now),
                    _ => self.history.last(&entry.key).max(entry.at) as f64,
                };
                scored.push((rank, Found { index, matched: Vec::new() }));
                continue;
            }
            let best = queries
                .iter()
                .filter_map(|q| q.score(&mut self.matcher, entry))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((score, matched)) = best {
                scored.push((score + habit(entry), Found { index, matched }));
            }
        }
        if scored.is_empty() && self.sum.is_none() {
            // Maybe there is a mistake in it.
            for (index, entry) in entries.iter().enumerate() {
                if let Some(count) = queries.iter().filter_map(|q| q.mistakes(entry)).min() {
                    let found = Found { index: Some(index), matched: Vec::new() };
                    scored.push((habit(entry) - MISTAKE * count as f64, found));
                }
            }
        }
        if self.sum.is_some() {
            // Digits match all kinds of things, but nobody is looking for those.
            // Unless it is no sum after all, as in the mode `1920x1200`.
            let word = typed.trim().to_lowercase();
            let meant = |title: &str| title.split_whitespace().any(|w| w.starts_with(&word));
            scored.retain(|(_, f)| {
                f.index.is_some_and(|at| meant(&entries[at].title.to_lowercase()))
            });
            scored.push((f64::NEG_INFINITY, Found { index: None, matched: Vec::new() }));
        }
        // The sort is stable, so equal scores stay in the order of the list.
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.found = scored.into_iter().map(|(_, f)| f).collect();
        self.selected = 0;
        self.moved = false;
        self.asked = None;
        self.top = 0;
    }
}

struct Query {
    fuzzy: Pattern,
    exact: Pattern,
    words: Vec<String>,
}

fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    words.map(str::to_owned).collect()
}

impl Query {
    fn new(q: &str) -> Self {
        let make = |kind| Pattern::new(q, CaseMatching::Ignore, Normalization::Smart, kind);
        Query { fuzzy: make(AtomKind::Fuzzy), exact: make(AtomKind::Substring), words: words(q) }
    }

    /// Mistakes that lead from the title to what was typed, if there are few. Any
    /// short word would be close to some other one, so those have to be right.
    fn mistakes(&self, entry: &Entry) -> Option<usize> {
        let title = words(&entry.title);
        let mut count = 0;
        for typed in &self.words {
            let most = match typed.chars().count() {
                0..=3 => 0,
                4..=7 => 1,
                _ => 2,
            };
            let least = title.iter().map(|word| typo::distance_so_far(typed, word)).min();
            count += least.filter(|least| *least <= most)?;
        }
        (count > 0).then_some(count)
    }

    fn score(&self, matcher: &mut Matcher, entry: &Entry) -> Option<(f64, Vec<u32>)> {
        let mut buf = Vec::new();
        let mut matched = Vec::new();
        let title = Utf32Str::new(&entry.title, &mut buf);
        if let Some(score) = self.fuzzy.indices(title, matcher, &mut matched) {
            matched.sort_unstable();
            matched.dedup();
            // Of two equal matches the shorter title is the closer one.
            let length = entry.title.chars().count() as f64;
            return Some((score as f64 - length * 0.1, matched));
        }
        // Otherwise every word has to appear literally somewhere, which keeps
        // descriptions and paths from adding noise.
        let all = format!("{} {} {}", entry.title, entry.detail, entry.keywords);
        let score = self.exact.score(Utf32Str::new(&all, &mut buf), matcher)?;
        Some((score as f64 * 0.4, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, detail: &str, keywords: &str) -> Entry {
        Entry {
            key: title.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            keywords: keywords.to_owned(),
            ..Entry::default()
        }
    }

    fn launcher() -> Launcher {
        let mut l = Launcher::new(History::default());
        l.set_entries(
            Mode::Apps,
            vec![
                entry("Files", "File Manager", "folder nautilus"),
                entry("Firewall", "Settings", ""),
                entry("GNU Image Manipulation Program", "Image Editor", "gimp"),
                entry("Spotify", "Music Player", ""),
                entry("Zen Browser", "Web Browser", "internet firefox"),
            ],
        );
        l.set_entries(
            Mode::Pdf,
            vec![entry("Алгебра", "~/uni/year-1", ""), entry("contract", "~/work", "")],
        );
        l.open(Mode::Apps);
        l
    }

    fn type_us(l: &mut Launcher, s: &str) {
        s.chars().for_each(|c| l.insert(&c.to_string(), Some(c)));
    }

    fn titles(l: &Launcher) -> Vec<&str> {
        l.page().map(|(_, e, _, _)| e.title.as_str()).collect()
    }

    #[test]
    fn title_matches_come_before_keyword_matches() {
        let mut l = launcher();
        type_us(&mut l, "fire");
        assert_eq!(titles(&l), ["Firewall", "Zen Browser"]);
        l.clear();
        type_us(&mut l, "gimp");
        assert_eq!(titles(&l), ["GNU Image Manipulation Program"]);
    }

    #[test]
    fn a_mistake_still_finds_what_was_meant() {
        let mut l = launcher();
        let mut find = |typed: &str| {
            l.clear();
            type_us(&mut l, typed);
            titles(&l).into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        // Swapped, wrong, and one too many, also before all of it is there.
        for typed in ["fierwall", "fierw", "fitewall", "firewwall", "FIERWALL"] {
            assert_eq!(find(typed), ["Firewall"], "{typed}");
        }
        for typed in ["zen borwser", "manipualtoin", "spto"] {
            assert_eq!(find(typed).len(), 1, "{typed}");
        }
        // Short words have to be right, and so has most of a long one.
        for typed in ["spx", "zwn browser", "fxrxwxll", "sptofiyy", "zzzz", "???"] {
            assert!(find(typed).is_empty(), "{typed}");
        }
        // One that matches as it is stays alone.
        assert_eq!(find("fire"), ["Firewall", "Zen Browser"]);
    }

    #[test]
    fn the_closest_title_comes_first_and_then_habit() {
        let mut l = Launcher::new(History::default());
        let all = ["Calculator", "Calendula", "Calendar"];
        l.set_entries(Mode::Apps, all.map(|title| entry(title, "", "")).into());
        l.record("Calculator");
        l.open(Mode::Apps);
        type_us(&mut l, "claendar");
        assert_eq!(titles(&l), ["Calendar"]);
        l.clear();
        type_us(&mut l, "claendla");
        assert_eq!(titles(&l), ["Calendula", "Calendar"]);
        l.record("Calendar");
        l.clear();
        type_us(&mut l, "claen");
        assert_eq!(titles(&l), ["Calendar", "Calendula"]);
    }

    #[test]
    fn bulgarian_layout_still_finds_latin_names() {
        let mut l = launcher();
        for (typed, us) in [("с", 's'), ("п", 'p'), ("о", 'o'), ("т", 't')] {
            l.insert(typed, Some(us));
        }
        assert_eq!(l.query(), "спот");
        assert_eq!(titles(&l), ["Spotify"]);
        l.backspace();
        assert_eq!(l.query(), "спо");
        l.clear();
        for (typed, us) in [("с", 's'), ("о", 'o'), ("п", 'p'), ("т", 't')] {
            l.insert(typed, Some(us));
        }
        assert_eq!(titles(&l), ["Spotify"], "swapped letters in the other layout");
    }

    #[test]
    fn cyrillic_names_match_what_was_typed() {
        let mut l = launcher();
        l.open(Mode::Pdf);
        for (typed, us) in [("а", 'a'), ("л", 'l'), ("г", 'g')] {
            l.insert(typed, Some(us));
        }
        assert_eq!(titles(&l), ["Алгебра"]);
    }

    #[test]
    fn paths_are_searchable() {
        let mut l = launcher();
        l.open(Mode::Pdf);
        type_us(&mut l, "year work");
        assert!(titles(&l).is_empty());
        l.delete_word();
        type_us(&mut l, "uni");
        assert_eq!(titles(&l), ["Алгебра"]);
    }

    #[test]
    fn habit_ranks_favourites_first() {
        let mut l = launcher();
        assert_eq!(titles(&l)[0], "Files");
        l.record("Spotify");
        l.open(Mode::Apps);
        assert_eq!(titles(&l)[0], "Spotify");
        l.record("Firewall");
        l.record("Firewall");
        type_us(&mut l, "fi");
        assert_eq!(titles(&l)[0], "Firewall");
    }

    #[test]
    fn files_are_listed_by_when_they_were_new_or_opened() {
        let mut l = Launcher::new(History::default());
        let at = |title, at| Entry { at, ..entry(title, "", "") };
        l.set_entries(Mode::Pdf, vec![at("new", 30), at("older", 20), at("oldest", 10)]);
        l.open(Mode::Pdf);
        assert_eq!(titles(&l), ["new", "older", "oldest"]);
        l.set_now(25);
        l.record("oldest");
        l.open(Mode::Pdf);
        assert_eq!(titles(&l), ["new", "oldest", "older"]);
        // Another one arrives while the list is open. Enter opens that one,
        // unless something else was picked.
        let more = || vec![at("newest", 40), at("new", 30), at("older", 20)];
        l.set_entries(Mode::Pdf, more());
        assert_eq!(l.selected().unwrap().title, "newest");
        l.step(1);
        l.set_entries(Mode::Pdf, [vec![at("just now", 50)], more()].concat());
        assert_eq!(l.selected().unwrap().title, "new");
    }

    #[test]
    fn sums_are_answered_alone() {
        let mut l = launcher();
        l.set_entries(Mode::Apps, vec![entry("2048 b2*21", "", ""); 5]);
        type_us(&mut l, "2*21");
        assert_eq!(titles(&l), ["= 42"]);
        assert_eq!(l.selected().unwrap().target, Target::Copy("42".into()));
        assert_eq!((l.matches(), l.total()), (1, 5));
        l.clear();
        for (typed, us) in [("с", 's'), ("я", 'q'), ("р", 'r'), ("т", 't'), ("(", '9'), ("9", '9')]
        {
            l.insert(typed, Some(us));
        }
        assert_eq!(titles(&l), ["= 3"]);
        l.set_entries(Mode::Apps, vec![entry("eDP-1 1920x1200 165 Hz", "", "")]);
        l.clear();
        type_us(&mut l, "1920x1200");
        assert_eq!(titles(&l), ["eDP-1 1920x1200 165 Hz", "= 2304000"]);
        l.open(Mode::Pdf);
        type_us(&mut l, "2*21");
        assert!(l.selected().is_none());
    }

    #[test]
    fn quiet_entries_wait_for_a_query_and_some_ask() {
        let mut l = launcher();
        let command = |title: &str, ask| Entry {
            quiet: true,
            target: Target::Command { line: "true".into(), ask },
            ..entry(title, "", "")
        };
        let apps =
            vec![entry("Restaurant", "", ""), command("restart", true), command("rest", false)];
        l.set_entries(Mode::Apps, apps);
        assert_eq!((titles(&l), l.total()), (vec!["Restaurant"], 1));
        let t = Instant::now();
        type_us(&mut l, "rest");
        assert_eq!(titles(&l)[0], "Restaurant");
        assert!(l.confirm(t));
        type_us(&mut l, "art");
        assert_eq!(l.selected().unwrap().title, "restart");
        assert!(!l.is_asking() && !l.confirm(t) && l.is_asking());
        // One press can arrive as two.
        assert!(!l.confirm(t + Duration::from_millis(80)));
        assert!(l.confirm(t + Duration::from_millis(900)));
        l.backspace();
        assert!(!l.is_asking());
    }

    #[test]
    fn selection_wraps_scrolls_and_survives_rescans() {
        let mut l = Launcher::new(History::default());
        let many = |n| (0..n).map(|i| entry(&format!("app{i:02}"), "", "")).collect::<Vec<_>>();
        l.set_entries(Mode::Apps, many(20));
        l.open(Mode::Apps);
        l.step(-1);
        assert_eq!(l.selected().unwrap().title, "app19");
        assert_eq!(titles(&l).len(), PAGE);
        assert_eq!(*titles(&l).last().unwrap(), "app19");
        l.step(1);
        assert_eq!(titles(&l)[0], "app00");
        l.step_page(1);
        assert_eq!(l.selected().unwrap().title, "app09");
        l.set_entries(Mode::Apps, many(30));
        assert_eq!(l.selected().unwrap().title, "app09");
        l.select(29);
        l.select(25);
        assert_eq!(l.remove().unwrap().title, "app25");
        assert_eq!(l.selected().unwrap().title, "app26");
        assert_eq!(titles(&l)[0], "app20");
        l.set_entries(Mode::Apps, Vec::new());
        assert!(l.selected().is_none() && l.remove().is_none());
        l.step(1);
        l.step_page(-1);
    }
}
