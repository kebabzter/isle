//! What the keys mean, on any layout.

use xkbcommon::xkb;

/// The character a key types on a US layout, from its evdev code.
pub fn us(code: u32) -> Option<char> {
    let row = |first: u32, chars: &str| {
        code.checked_sub(first).and_then(|i| chars.chars().nth(i as usize))
    };
    row(2, "1234567890-=")
        .or_else(|| row(16, "qwertyuiop[]"))
        .or_else(|| row(30, "asdfghjkl;'`"))
        .or_else(|| row(43, "\\zxcvbnm,./"))
        .or_else(|| row(57, " "))
}

/// Whether each layout of a keymap types the letters from a to z. On the others,
/// keys count by their place.
pub fn latin(keymap: &str) -> Vec<bool> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let (format, flags) = (xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_string(&context, keymap.into(), format, flags);
    keymap.as_ref().map(latin_layouts).unwrap_or_default()
}

fn latin_layouts(keymap: &xkb::Keymap) -> Vec<bool> {
    let letters = || (16..=50).filter(|code| us(*code).is_some_and(|c| c.is_ascii_alphabetic()));
    let is_latin = |code: u32, layout: u32| {
        // The codes of xkb are 8 higher.
        let typed = keymap.key_get_syms_by_level((code + 8).into(), layout, 0);
        typed.first().and_then(|t| t.key_char()).is_some_and(|c| c.is_ascii_alphabetic())
    };
    (0..keymap.num_layouts())
        .map(|layout| letters().filter(|code| is_latin(*code, layout)).count() > 13)
        .collect()
}

/// The shortcut that a key stands for. What is written on the key counts, as
/// isle names its keys on screen. With another alphabet, it is the key in the
/// same place on a US keyboard.
pub fn shortcut(typed: Option<char>, code: u32, latin: bool) -> Option<char> {
    let place = us(code);
    if !latin && place.is_some() {
        return place;
    }
    match typed.map(|c| c.to_ascii_lowercase()) {
        Some(c) if c.is_ascii_alphanumeric() || "-=;:.[] ".contains(c) => Some(c),
        Some('+') => Some('='),
        Some('_') => Some('-'),
        Some('{') => Some('['),
        Some('}') => Some(']'),
        // With shift, on the many layouts that have a plus there.
        Some('*') if place == Some(']') => Some('='),
        // Some layouts need shift for digits. Nobody should, to get to a slide.
        _ => place.filter(|_| (2..=13).contains(&code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keymap(layout: &str, variant: &str) -> xkb::Keymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
        xkb::Keymap::new_from_names(&context, "", "", layout, variant, None, flags).unwrap()
    }

    /// The shortcut of each key of a layout, with and without shift.
    fn all(layout: &str, variant: &str) -> Vec<(u32, u32, Option<char>, Option<char>)> {
        let keymap = keymap(layout, variant);
        let latin = latin_layouts(&keymap)[0];
        let keys = (2..=57).flat_map(|code| [(code, 0), (code, 1)]);
        keys.map(|(code, level)| {
            let typed = keymap.key_get_syms_by_level((code + 8).into(), 0, level);
            let typed = typed.first().and_then(|t| t.key_char());
            (code, level, typed, shortcut(typed, code, latin))
        })
        .collect()
    }

    #[test]
    fn a_shortcut_is_what_is_written_on_the_key() {
        let layouts = [
            ("us", ""),
            ("us", "dvorak"),
            ("us", "colemak"),
            ("fr", ""),
            ("de", ""),
            ("cz", ""),
            ("es", ""),
            ("se", ""),
            ("pl", ""),
            ("tr", ""),
        ];
        for (layout, variant) in layouts {
            let all = all(layout, variant);
            for c in 'a'..='z' {
                let places: Vec<_> = all.iter().filter(|k| k.3 == Some(c)).collect();
                assert!(!places.is_empty(), "no {c} on {layout} {variant}");
                let right = |t: char| t.to_ascii_lowercase() == c;
                assert!(places.iter().all(|k| k.2.is_some_and(right)), "{layout}: {places:?}");
            }
            // The slides can be reached without shift, and everything else
            // somehow.
            let bare = |c| all.iter().any(|k| k.1 == 0 && k.3 == Some(c));
            let missing: Vec<char> = ('1'..='7').filter(|c| !bare(*c)).collect();
            let typed = if layout == "fr" { vec!['6'] } else { vec![] };
            let typed = if layout == "cz" { vec!['1'] } else { typed };
            assert_eq!(missing, typed, "{layout} {variant}");
            for c in ['-', '=', ' '] {
                assert!(all.iter().any(|k| k.3 == Some(c)), "no {c:?} on {layout} {variant}");
            }
        }
    }

    #[test]
    fn other_alphabets_go_by_place() {
        for (layout, variant) in [("bg", ""), ("bg", "phonetic"), ("ru", ""), ("gr", "")] {
            for (code, _, typed, shortcut) in all(layout, variant) {
                assert_eq!(shortcut, us(code).or(shortcut), "{layout} {variant} {typed:?}");
            }
        }
        let text = keymap("us,bg,fr", ",phonetic,").get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        assert_eq!(latin(&text), [true, false, true]);
        assert_eq!(latin("nonsense"), Vec::<bool>::new());
        // The number pad is the same everywhere.
        for latin in [true, false] {
            assert_eq!(shortcut(Some('5'), 76, latin), Some('5'));
            assert_eq!(shortcut(Some('+'), 78, latin), Some('='));
            assert_eq!(shortcut(Some('\r'), 28, latin), None);
            // Shift makes the steps of these small, and changes the sign.
            assert_eq!(
                [(']', 27), ('}', 27)].map(|(c, n)| shortcut(Some(c), n, latin)),
                [Some(']'); 2]
            );
            assert_eq!(
                [('[', 26), ('{', 26)].map(|(c, n)| shortcut(Some(c), n, latin)),
                [Some('['); 2]
            );
            assert_eq!(shortcut(None, 103, latin), None);
        }
    }

    #[test]
    fn maps_evdev_codes() {
        let typed: String = [31, 25, 24, 20, 23, 33, 21].into_iter().filter_map(us).collect();
        assert_eq!(typed, "spotify");
        assert_eq!((us(57), us(2), us(11), us(53)), (Some(' '), Some('1'), Some('0'), Some('/')));
        // Escape, backspace, enter, control, shift, F1.
        for code in [1, 14, 28, 29, 42, 59] {
            assert_eq!(us(code), None, "{code}");
        }
    }
}
