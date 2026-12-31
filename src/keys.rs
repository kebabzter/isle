//! Physical keys, for shortcuts and searches that ignore the active layout.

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

#[cfg(test)]
mod tests {
    use super::us;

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
