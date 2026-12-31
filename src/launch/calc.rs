//! Sums typed into the launcher.

use std::{iter::Peekable, str::Chars};

/// The result of a sum such as `12*1.5`, ready to be copied. `None` for text
/// that is no sum, including a lone number.
pub fn answer(text: &str) -> Option<String> {
    // Digits alone may be the start of a name, as in `7zip`.
    let sum = text.trim().trim_end_matches('=');
    let mut p = Parser { rest: sum.chars().peekable(), sums: 0, depth: 0 };
    let value = p.sum()?;
    if p.peek().is_some() || p.sums == 0 || !value.is_finite() {
        return None;
    }
    Some(format(value))
}

/// Twelve digits hide the error of binary fractions, as in 0.1 + 0.2.
fn format(value: f64) -> String {
    // Whole numbers are exact up to here.
    if value.fract() == 0.0 && value.abs() <= (1u64 << 53) as f64 {
        return (value as i64).to_string();
    }
    if !(1e-6..1e15).contains(&value.abs()) {
        return format!("{:e}", format!("{value:.11e}").parse::<f64>().unwrap_or(value));
    }
    let whole = value.abs().log10().floor() as i32 + 1;
    let text = format!("{value:.*}", (12 - whole).max(0) as usize);
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').into(),
        false => text,
    }
}

struct Parser<'a> {
    rest: Peekable<Chars<'a>>,
    /// Operations so far.
    sums: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<char> {
        while self.rest.next_if(|c| c.is_whitespace()).is_some() {}
        self.rest.peek().copied()
    }

    fn eat(&mut self, wanted: &[char]) -> Option<char> {
        let c = self.peek().filter(|c| wanted.contains(c))?;
        self.rest.next();
        Some(c)
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(sign) = self.eat(&['+', '-', '−']) {
            let other = self.product()?;
            let size = value.abs().max(other.abs());
            value = if sign == '+' { value + other } else { value - other };
            if value.abs() < size * 1e-12 {
                // Only the error is left, as in 0.1 + 0.2 - 0.3.
                value = 0.0;
            }
            self.sums += 1;
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.signed()?;
        while let Some(sign) = self.eat(&['*', '×', 'x', 'х', '/', '÷', ':']) {
            let other = self.signed()?;
            let divide = matches!(sign, '/' | '÷' | ':');
            value = if divide { value / other } else { value * other };
            self.sums += 1;
        }
        Some(value)
    }

    /// A sign binds less than a power: -2^2 is -4.
    fn signed(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 50 {
            return None;
        }
        let value = match self.eat(&['+', '-', '−']) {
            Some('+') => self.signed(),
            Some(_) => self.signed().map(|v| -v),
            None => self.power(),
        };
        self.depth -= 1;
        value
    }

    fn power(&mut self) -> Option<f64> {
        let mut base = self.value()?;
        while self.eat(&['%']).is_some() {
            base /= 100.0;
            self.sums += 1;
        }
        if self.eat(&['^']).is_none() {
            return Some(base);
        }
        self.sums += 1;
        // From right to left: 2^3^2 is 2^9.
        Some(base.powf(self.signed()?))
    }

    fn value(&mut self) -> Option<f64> {
        if self.eat(&['(']).is_some() {
            let value = self.sum()?;
            // The last brackets may still be missing while someone types.
            return (self.eat(&[')']).is_some() || self.peek().is_none()).then_some(value);
        }
        let mut word = String::new();
        if self.peek()?.is_alphabetic() {
            while let Some(c) = self.rest.next_if(|c| c.is_alphabetic()) {
                word.push(c);
            }
            return self.named(&word);
        }
        // The decimal sign is a comma in much of Europe.
        while let Some(c) = self.rest.next_if(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
            word.push(if c == ',' { '.' } else { c });
        }
        word.parse().ok()
    }

    fn named(&mut self, word: &str) -> Option<f64> {
        let function: fn(f64) -> f64 = match word {
            "pi" | "π" => return Some(std::f64::consts::PI),
            "e" => return Some(std::f64::consts::E),
            "sqrt" => f64::sqrt,
            "sin" => f64::sin,
            "cos" => f64::cos,
            "tan" => f64::tan,
            "ln" => f64::ln,
            "log" => f64::log10,
            "abs" => f64::abs,
            _ => return None,
        };
        if self.peek() != Some('(') {
            return None;
        }
        self.sums += 1;
        Some(function(self.value()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates() {
        for (sum, result) in [
            ("1200*0.2", "240"),
            ("0,1 + 0,2", "0.3"),
            ("2+3*4-1", "13"),
            ("(2+3)*4", "20"),
            ("(2+3)*(4", "20"),
            ("-2^2", "-4"),
            ("2^-1", "0.5"),
            ("2^3^2", "512"),
            ("80*15%", "12"),
            ("10/4 =", "2.5"),
            ("10 x 4", "40"),
            ("1/3", "0.333333333333"),
            ("2000/3", "666.666666667"),
            ("sqrt(2)^2", "2"),
            ("2*pi", "6.28318530718"),
            ("1-1", "0"),
            ("10^20", "1e20"),
            ("1/10^9", "1e-9"),
            ("123456789012*1", "123456789012"),
            ("5--2", "7"),
            ("0.1+0.2-0.3", "0"),
            ("4.35*100-435", "0"),
            ("1/4096", "0.000244140625"),
            ("2^50", "1125899906842624"),
        ] {
            assert_eq!(answer(sum).as_deref(), Some(result), "{sum}");
        }
    }

    #[test]
    fn leaves_names_alone() {
        let deep = "(".repeat(100_000);
        for text in [
            "", "7", "7zip", "zen", "-", "1/", "1/0", "e", "pi", "x", "c++", "2 3", "1.2.3+1",
            "()", "log", "0/0", "sqrt(-1)", "gtk-4", &deep, "sin", "2(3)",
        ] {
            assert_eq!(answer(text), None, "{text:.20}");
        }
    }
}
