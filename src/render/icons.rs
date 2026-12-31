//! The icons, from Phosphor Bold (MIT, see `assets/LICENSE-phosphor`). They are part
//! of the program, so no icon font has to be installed.

use std::ops::RangeInclusive;

/// Made by `assets/icons.py`, which lists them in the same order.
pub const FONT: &[u8] = include_bytes!("../../assets/icons.ttf");
pub const FAMILY: &str = "isle icons";
/// From the baseline up to the middle of the square, for a square of 1.
pub const MIDDLE: f32 = 448.0 / 1024.0;

/// All of them, up to `CROSS`.
pub const ALL: RangeInclusive<char> = '\u{100000}'..='\u{10001b}';

/// Whether this is one of them. Others can turn up in what programs send.
pub fn is_ours(g: &str) -> bool {
    g.starts_with(|c| ALL.contains(&c))
}

pub const TIMER: &str = "\u{100000}";
pub const PLAY: &str = "\u{100001}";
pub const PAUSE: &str = "\u{100002}";
pub const BACK: &str = "\u{100003}";
pub const FORWARD: &str = "\u{100004}";
pub const BELL: &str = "\u{100005}";
pub const BELL_OFF: &str = "\u{100006}";
pub const BELL_RINGS: &str = "\u{100007}";
/// Muted, then by loudness.
pub const SPEAKER: [&str; 4] = ["\u{100008}", "\u{100009}", "\u{10000a}", "\u{10000b}"];
pub const OUTPUT: &str = "\u{10000c}";
pub const MIC: &str = "\u{10000d}";
pub const MIC_OFF: &str = "\u{10000e}";
/// By charge.
pub const BATTERY: [&str; 5] =
    ["\u{10000f}", "\u{100010}", "\u{100011}", "\u{100012}", "\u{100013}"];
pub const PLUG: &str = "\u{100014}";
/// By strength.
pub const WIFI: [&str; 3] = ["\u{100015}", "\u{100016}", "\u{100017}"];
pub const OFFLINE: &str = "\u{100018}";
pub const WIRED: &str = "\u{100019}";
pub const GLOBE: &str = "\u{10001a}";
pub const CROSS: &str = "\u{10001b}";
