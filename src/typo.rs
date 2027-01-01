//! Finds out what someone meant who made a mistake while typing.

/// Mistakes between a word and each beginning of another one, the shortest
/// first. A wrong letter is one, and so is one that is missing or too many, or
/// two that are swapped.
fn mistakes(typed: &str, word: &str) -> Vec<usize> {
    let word: Vec<char> = word.chars().collect();
    let (mut older, mut old) = (Vec::new(), (0..=word.len()).collect::<Vec<_>>());
    let mut last = None;
    for (i, x) in typed.chars().enumerate() {
        let mut row = vec![i + 1];
        for (j, y) in word.iter().enumerate() {
            let other = old[j] + (x != *y) as usize;
            let mut least = other.min(old[j + 1] + 1).min(row[j] + 1);
            if j > 0 && last == Some(*y) && word[j - 1] == x {
                least = least.min(older[j - 1] + 1);
            }
            row.push(least);
        }
        (older, old) = (old, row);
        last = Some(x);
    }
    old
}

pub fn distance(typed: &str, word: &str) -> usize {
    mistakes(typed, word).pop().unwrap_or(0)
}

/// The same for a word that may not be complete yet.
pub fn distance_so_far(typed: &str, word: &str) -> usize {
    mistakes(typed, word).into_iter().min().unwrap_or(0)
}

/// The name that someone may have meant, if one is close enough.
pub fn near<'a>(typed: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let most = if typed.chars().count() < 4 { 1 } else { 2 };
    let all = known.into_iter().map(|name| (distance(typed, name), name));
    let begun = |name: &str| !typed.is_empty() && name.starts_with(typed);
    all.filter(|(d, name)| *d <= most || (*d <= 4 && begun(name))).min().map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_mistakes() {
        for (typed, word, count) in [
            ("font", "font", 0),
            ("fnot", "font", 1),
            ("fon", "font", 1),
            ("fonnt", "font", 1),
            ("fomt", "font", 1),
            ("fierfxo", "firefox", 2),
            ("", "font", 4),
            ("време", "верме", 1),
        ] {
            assert_eq!(distance(typed, word), count, "{typed}");
            assert_eq!(distance(word, typed), count, "{typed}");
        }
        assert_eq!((distance("fierf", "firefox"), distance_so_far("fierf", "firefox")), (3, 1));
        assert_eq!(distance_so_far("firefox", "fire"), 3);
    }

    #[test]
    fn guesses_what_was_meant() {
        let near = |typed| near(typed, ["load", "mic", "music", "time", "timer"]);
        assert_eq!(near("lod"), Some("load"));
        assert_eq!(near("tiem"), Some("time"));
        assert_eq!(near("mus"), Some("music"));
        for nothing in ["abc", "weather", ""] {
            assert_eq!(near(nothing), None, "{nothing}");
        }
    }
}
