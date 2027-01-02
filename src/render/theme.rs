use serde::{Deserialize, Deserializer, de::Error};

/// An opaque sRGB colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// This colour with a share of another one mixed in.
    pub fn mix(self, other: Rgb, share: f32) -> Rgb {
        // `f32::round` is a slow call, and this runs for whole areas of pixels.
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share + 0.5) as u8;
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
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Shapes are round and smooth, not square as in a terminal.
    pub round: bool,
    pub shine: Shine,
}

/// How something lights up while isle waits for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shine {
    /// One letter after the other, as if someone typed it.
    #[default]
    Letters,
    /// A soft light passes over it.
    Smooth,
}

/// What kind of program it looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vibe {
    /// A monospaced font, square shapes and dots.
    #[default]
    Terminal,
    /// The font of other apps, and round shapes.
    Clean,
}

impl Vibe {
    pub fn parse(name: &str) -> Option<Vibe> {
        [Vibe::Terminal, Vibe::Clean].into_iter().find(|vibe| vibe.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Vibe::Terminal => "terminal",
            Vibe::Clean => "clean",
        }
    }

    pub fn other(self) -> Vibe {
        match self {
            Vibe::Terminal => Vibe::Clean,
            Vibe::Clean => Vibe::Terminal,
        }
    }
}

/// The name of a colour in the settings.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Shade {
    Base,
    Bright,
    Text,
    Dim,
    Faint,
    Red,
    Clay,
    Yellow,
    Green,
    Aqua,
    Blue,
    Plum,
}

/// Ready-made colours.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Palette {
    /// Pale ink on a dark, warm brown. It was called isle at first.
    #[default]
    #[serde(alias = "isle")]
    Basement,
    /// Dark ink on old paper.
    Grandpa,
    /// Black.
    Dark,
    /// White.
    Light,
    Gruvbox,
    GruvboxLight,
    Catppuccin,
    CatppuccinLight,
    Nord,
    NordLight,
    TokyoNight,
    TokyoNightLight,
}

impl Palette {
    pub fn colors(self) -> Theme {
        // In the order of the fields. The base is a shade away from what the
        // windows usually have, as in the default.
        let [base, bright, text, dim, faint, red, clay, yellow, green, aqua, blue, plum] =
            match self {
                Palette::Basement => return Theme::default(),
                Palette::Grandpa => [
                    0xF4EBD2, 0x2B2415, 0x4A402C, 0x746849, 0xD8CCAB, 0xCC2317, 0xD04415, 0xB86E00,
                    0x6B8308, 0x2B8854, 0x187F94, 0xB33F7D,
                ],
                Palette::Dark => [
                    0x000000, 0xF5F5F5, 0xC9C9C9, 0x8E8E8E, 0x363636, 0xFF5C57, 0xFF8A5C, 0xF2B63C,
                    0xA5D146, 0x4FD1A5, 0x57B0F2, 0xE08AD0,
                ],
                Palette::Light => [
                    0xFBFBFB, 0x171717, 0x3B3B3B, 0x696969, 0xD6D6D6, 0xCF222E, 0xE04406, 0xCD7200,
                    0x4B9A08, 0x048D64, 0x0677F8, 0xA2338F,
                ],
                Palette::Gruvbox => [
                    0x32302F, 0xFBF1C7, 0xD5C4A1, 0xA89984, 0x504945, 0xFE6752, 0xFE8019, 0xFABD2F,
                    0xB8BB26, 0x8EC07C, 0x83A598, 0xD3869B,
                ],
                Palette::GruvboxLight => [
                    0xF2E5BC, 0x282828, 0x504945, 0x74675C, 0xD5C4A1, 0x9D0006, 0xAF3A03, 0x8F5B01,
                    0x6D6801, 0x38714F, 0x076678, 0x8F3F71,
                ],
                Palette::Catppuccin => [
                    0x313244, 0xCDD6F4, 0xBAC2DE, 0x9CA3C0, 0x585B70, 0xF38BA8, 0xFAB387, 0xF9E2AF,
                    0xA6E3A1, 0x94E2D5, 0x89B4FA, 0xCBA6F7,
                ],
                Palette::CatppuccinLight => [
                    0xE6E9EF, 0x33364D, 0x4C4F69, 0x676A80, 0xCCD0DA, 0xD00937, 0xB44402, 0x955B00,
                    0x1F7901, 0x03747A, 0x135CEA, 0x8637ED,
                ],
                Palette::Nord => [
                    0x3B4252, 0xECEFF4, 0xD8DEE9, 0xAAB3C5, 0x5A657C, 0xF6919B, 0xE79C84, 0xEBCB8B,
                    0xA3BE8C, 0x8FBCBB, 0x8AB2DA, 0xCCA4C4,
                ],
                Palette::NordLight => [
                    0xE5E9F0, 0x2E3440, 0x434C5E, 0x5E6A82, 0xC5CEDD, 0xA64B55, 0x9A5641, 0x816424,
                    0x576F41, 0x446F6E, 0x486A94, 0x815D7A,
                ],
                Palette::TokyoNight => [
                    0x24283B, 0xC0CAF5, 0xA9B1D6, 0x828BB8, 0x3B4261, 0xF7768E, 0xFF9E64, 0xE0AF68,
                    0x9ECE6A, 0x73DACA, 0x7AA2F7, 0xBB9AF7,
                ],
                Palette::TokyoNightLight => [
                    0xE1E2E7, 0x232946, 0x3A4268, 0x5B6497, 0xC4C8DA, 0xC8004C, 0x9B5001, 0x7E5E30,
                    0x506C30, 0x03715D, 0x0660CA, 0x823AD7,
                ],
            }
            .map(|hex: u32| Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8));
        let (round, shine) = (false, Shine::default());
        Theme {
            base,
            bright,
            text,
            dim,
            faint,
            red,
            clay,
            yellow,
            green,
            aqua,
            blue,
            plum,
            round,
            shine,
        }
    }
}

/// Radius of the corners of what is inside the box, if they are round.
const ROUND: f32 = 6.0;

impl Theme {
    /// That radius on a monitor of this scale. Small things are round all over.
    pub fn corner(&self, scale: f32) -> f32 {
        if self.round { ROUND * scale } else { 0.0 }
    }

    /// Dark ink on light paper.
    pub fn is_light(&self) -> bool {
        let sum = |c: Rgb| u16::from(c.0) + u16::from(c.1) + u16::from(c.2);
        sum(self.base) > sum(self.bright)
    }

    pub fn set(&mut self, shade: Shade, color: Rgb) {
        let field = match shade {
            Shade::Base => &mut self.base,
            Shade::Bright => &mut self.bright,
            Shade::Text => &mut self.text,
            Shade::Dim => &mut self.dim,
            Shade::Faint => &mut self.faint,
            Shade::Red => &mut self.red,
            Shade::Clay => &mut self.clay,
            Shade::Yellow => &mut self.yellow,
            Shade::Green => &mut self.green,
            Shade::Aqua => &mut self.aqua,
            Shade::Blue => &mut self.blue,
            Shade::Plum => &mut self.plum,
        };
        *field = color;
    }

    pub fn get(&self, shade: Shade) -> Rgb {
        match shade {
            Shade::Base => self.base,
            Shade::Bright => self.bright,
            Shade::Text => self.text,
            Shade::Dim => self.dim,
            Shade::Faint => self.faint,
            Shade::Red => self.red,
            Shade::Clay => self.clay,
            Shade::Yellow => self.yellow,
            Shade::Green => self.green,
            Shade::Aqua => self.aqua,
            Shade::Blue => self.blue,
            Shade::Plum => self.plum,
        }
    }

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
            red: Rgb(0xF3, 0x5D, 0x4C),
            clay: Rgb(0xD2, 0x7A, 0x65),
            yellow: Rgb(0xD7, 0x99, 0x21),
            green: Rgb(0xA8, 0xA6, 0x2F),
            aqua: Rgb(0x7A, 0xAF, 0x7C),
            blue: Rgb(0x5B, 0x9F, 0xA2),
            plum: Rgb(0xC1, 0x79, 0x99),
            round: false,
            shine: Shine::default(),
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
    fn every_theme_can_be_read() {
        let light = |c: Rgb| {
            let part = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.0) + 0.7152 * part(c.1) + 0.0722 * part(c.2)
        };
        use Palette::*;
        let dark = [Basement, Dark, Gruvbox, Catppuccin, Nord, TokyoNight];
        let bright = [Grandpa, Light, GruvboxLight, CatppuccinLight, NordLight, TokyoNightLight];
        for (palette, is_light) in
            dark.map(|p| (p, false)).into_iter().chain(bright.map(|p| (p, true)))
        {
            let t = palette.colors();
            assert_eq!(t.is_light(), is_light, "{palette:?}");
            assert_eq!(t.base == Rgb(0, 0, 0), palette == Dark, "{palette:?}");
            let contrast = |c: Rgb| {
                let (c, base) = (light(c) + 0.05, light(t.base) + 0.05);
                c.max(base) / c.min(base)
            };
            // On white, colours that are any darker look dull.
            let accent = if matches!(palette, Grandpa | Light) { 3.3 } else { 4.5 };
            for (name, color, least) in [
                ("bright", t.bright, 8.5),
                ("text", t.text, 6.5),
                ("dim", t.dim, 4.3),
                ("red", t.red, 4.5),
                ("clay", t.clay, accent),
                ("yellow", t.yellow, accent),
                ("green", t.green, accent),
                ("aqua", t.aqua, accent),
                ("blue", t.blue, accent),
                ("plum", t.plum, accent),
            ] {
                let found = contrast(color);
                assert!(found >= least, "{palette:?} {name}: {found:.1}");
            }
        }
    }

    #[test]
    fn finds_the_accent_for_a_colour() {
        use Palette::*;
        for t in [Basement, Grandpa, Dark, Light].map(Palette::colors) {
            let near = |hex| t.nearest(Rgb::parse(hex).unwrap());
            assert_eq!(near("#fbe983"), t.yellow);
            assert_eq!(near("#ff7537"), t.clay);
            assert_eq!(near("#e01b24"), t.clay, "red would mean trouble");
            assert_eq!(near("#c2c2c2"), t.text);
        }
    }
}
