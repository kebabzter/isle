use serde::{Deserialize, Deserializer, de::Error};

/// An opaque sRGB colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// This colour with a share of another one mixed in.
    pub fn mix(self, other: Rgb, share: f32) -> Rgb {
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share).round() as u8;
        Rgb(mix(self.0, other.0), mix(self.1, other.1), mix(self.2, other.2))
    }

    /// Where it is on the colour wheel, from 0 to 6. Greys are nowhere.
    fn hue(self) -> Option<f32> {
        let [r, g, b] = [self.0, self.1, self.2].map(f32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let span = max - min;
        match max {
            _ if span < 12.0 => None,
            m if m == r => Some(((g - b) / span).rem_euclid(6.0)),
            m if m == g => Some((b - r) / span + 2.0),
            _ => Some((r - g) / span + 4.0),
        }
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

impl Theme {
    /// The accent that comes closest to a colour from elsewhere. Red is not one
    /// of them, as it means trouble, nor is green, which is almost yellow.
    pub fn nearest(&self, color: Rgb) -> Rgb {
        let Some(hue) = color.hue() else { return self.text };
        let away = |accent: &Rgb| {
            let away = accent.hue().map_or(6.0, |h| (h - hue).abs());
            away.min(6.0 - away)
        };
        let accents = [self.clay, self.yellow, self.aqua, self.blue, self.plum];
        let closest = accents.into_iter().min_by(|a, b| away(a).total_cmp(&away(b)));
        closest.unwrap_or(self.text)
    }
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            // A shade lighter than the windows below, so that it stands out.
            base: Rgb(0x2B, 0x28, 0x1F),
            bright: Rgb(0xE8, 0xDD, 0xB5),
            text: Rgb(0xC8, 0xBC, 0x9A),
            dim: Rgb(0x9A, 0x93, 0x7B),
            faint: Rgb(0x4C, 0x48, 0x39),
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

    #[test]
    fn finds_the_accent_for_a_colour() {
        let t = Theme::default();
        let near = |hex| t.nearest(Rgb::parse(hex).unwrap());
        assert_eq!(near("#fbe983"), t.yellow);
        assert_eq!(near("#ff7537"), t.clay);
        assert_eq!(near("#e01b24"), t.clay, "red would mean trouble");
        assert_eq!(near("#c2c2c2"), t.text);
    }
}
