use serde::{Deserialize, Deserializer, de::Error};

/// An opaque sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// This colour with a share of another one mixed in.
    pub fn mix(self, other: Rgb, share: f32) -> Rgb {
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share).round() as u8;
        Rgb(mix(self.0, other.0), mix(self.1, other.1), mix(self.2, other.2))
    }

    pub fn parse(s: &str) -> Option<Rgb> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let part = |i| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Rgb(part(0)?, part(2)?, part(4)?))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| D::Error::custom(format!("expected #rrggbb, got {s:?}")))
    }
}

/// Colours, taken from the waybar and wofi stylesheets this tool replaces.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub base: Rgb,
    /// Frame, cursor and emphasised text.
    pub bright: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    /// Empty gauge cells, separators and the reveal cursor.
    pub faint: Rgb,
    pub red: Rgb,
    pub clay: Rgb,
    pub yellow: Rgb,
    pub green: Rgb,
    pub aqua: Rgb,
    pub blue: Rgb,
    pub plum: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            base: Rgb(0x18, 0x17, 0x12),
            bright: Rgb(0xE8, 0xDD, 0xB5),
            text: Rgb(0xC8, 0xBC, 0x9A),
            dim: Rgb(0x8E, 0x87, 0x70),
            faint: Rgb(0x3B, 0x38, 0x2C),
            red: Rgb(0xE0, 0x4B, 0x3C),
            clay: Rgb(0xC9, 0x6A, 0x5E),
            yellow: Rgb(0xD7, 0x99, 0x21),
            green: Rgb(0xA8, 0xA6, 0x2F),
            aqua: Rgb(0x7A, 0xAF, 0x7C),
            blue: Rgb(0x5B, 0x9F, 0xA2),
            plum: Rgb(0xC0, 0x78, 0x98),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colours() {
        assert_eq!(Rgb::parse("#181712"), Some(Rgb(0x18, 0x17, 0x12)));
        assert_eq!(Rgb::parse("181712"), None);
        assert_eq!(Rgb::parse("#18171"), None);
        assert_eq!(Rgb::parse("#18zz12"), None);
        assert_eq!(Rgb::parse("#ééé"), None);
    }
}
