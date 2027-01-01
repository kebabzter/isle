//! A weather tab for isle. Set your city, then build it into the folder for tabs:
//!
//!     mkdir -p ~/.config/isle/tabs
//!     rustc -O weather.rs -o ~/.config/isle/tabs/weather.10m
//!
//! The data is from https://open-meteo.com, which needs no account.

use std::process::{Command, exit};

const CITY: &str = "Berlin";

/// A line of a tab is 34 wide, so this is one bar for each hour.
const HOURS: usize = 34;

const RESET: &str = "\x1b[0m";
const BRIGHT: &str = "\x1b[1m";
const DIM: &str = "\x1b[90m";

fn main() {
    let places =
        get("https://geocoding-api.open-meteo.com/v1/search", &[("name", CITY), ("count", "1")]);
    let (Some(latitude), Some(longitude)) =
        (number(&places, "latitude"), number(&places, "longitude"))
    else {
        fail(&format!("there is no {CITY}"));
    };
    let forecast = get(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", latitude),
            ("longitude", longitude),
            ("current", "temperature_2m,weather_code,wind_speed_10m"),
            ("hourly", "temperature_2m"),
            ("forecast_hours", &HOURS.to_string()),
            ("daily", "weather_code,temperature_2m_min,temperature_2m_max"),
            ("forecast_days", "4"),
            ("timezone", "auto"),
            ("format", "csv"),
        ],
    );

    // Four tables with an empty line between them: the place, now, hours, days.
    let tables: Vec<Vec<Vec<&str>>> = forecast
        .split("\n\n")
        .map(|table| table.lines().skip(1).map(|row| row.split(',').collect()).collect())
        .collect();
    let [_, now, hours, days] = &tables[..] else { fail("open-meteo.com makes no sense") };

    let now = &now[0];
    let (icon, color, word) = weather(now[2]);
    println!(
        "\x1b[{color}m{icon} {RESET}{BRIGHT}{}°{RESET}{DIM} {word}\twind {} km/h{RESET}",
        round(now[1]),
        round(now[3]),
    );

    let warmth: Vec<f32> = hours.iter().map(|hour| parse(hour[1])).collect();
    let low = warmth.iter().copied().fold(f32::MAX, f32::min);
    let high = warmth.iter().copied().fold(f32::MIN, f32::max);
    for degrees in &warmth {
        let level = (degrees - low) / (high - low).max(1.0) * 7.0;
        let bar = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][level.round() as usize];
        print!("\x1b[{}m{bar}", heat(*degrees));
    }
    println!("{RESET}");

    // The time below every sixth bar, where there is room for it.
    let mut times = String::from("now");
    for (at, hour) in hours.iter().enumerate() {
        let time = &hour[0][11..13];
        if parse(time) % 6.0 == 0.0 && at > times.len() && at + 2 <= HOURS {
            times = format!("{times:at$}{time}");
        }
    }
    println!("{DIM}{times}{RESET}\n");

    for day in &days[1..] {
        let (icon, color, word) = weather(day[1]);
        let (low, high) = (parse(day[2]), parse(day[3]));
        println!(
            "{DIM}{}  \x1b[{color}m{icon}{RESET}{DIM}  {word}\t\x1b[{}m{low:.0}°  \x1b[{}m{:>3}°{RESET}",
            weekday(day[0]),
            heat(low),
            heat(high),
            round(day[3]),
        );
    }
}

/// An icon from a Nerd Font, its colour, and a word. The codes are explained at
/// https://open-meteo.com/en/docs.
fn weather(code: &str) -> (char, u8, &'static str) {
    match parse(code) as u8 {
        0 | 1 => ('\u{e30d}', 33, "clear"),
        2 | 3 => ('\u{e312}', 37, "cloudy"),
        45 | 48 => ('\u{e313}', 90, "fog"),
        71..=77 | 85 | 86 => ('\u{e31a}', 36, "snow"),
        95.. => ('\u{e31d}', 35, "storm"),
        _ => ('\u{e318}', 34, "rain"),
    }
}

/// Blue, aqua, yellow or red. isle takes them from its theme.
fn heat(degrees: f32) -> u8 {
    match degrees {
        ..2.0 => 34,
        ..15.0 => 36,
        ..28.0 => 33,
        _ => 31,
    }
}

/// The weekday of a date such as 2027-01-31.
fn weekday(date: &str) -> &'static str {
    let parts: Vec<i32> = date.split('-').filter_map(|n| n.parse().ok()).collect();
    let (mut year, month, day) = (parts[0], parts[1], parts[2]);
    year -= (month < 3) as i32;
    let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][month as usize - 1];
    let at = (year + year / 4 - year / 100 + year / 400 + shift + day) % 7;
    ["sun", "mon", "tue", "wed", "thu", "fri", "sat"][at as usize]
}

fn parse(text: &str) -> f32 {
    text.trim().parse().unwrap_or_default()
}

fn round(text: &str) -> i32 {
    parse(text).round() as i32
}

/// The number after a name in JSON.
fn number<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = json.split_once(&format!("\"{name}\":"))?;
    rest.split([',', '}']).next()
}

fn get(url: &str, query: &[(&str, &str)]) -> String {
    let mut curl = Command::new("curl");
    curl.args(["--silent", "--show-error", "--fail", "--max-time", "8", "--get", url]);
    for (name, value) in query {
        curl.arg("--data-urlencode").arg(format!("{name}={value}"));
    }
    match curl.output() {
        Ok(answer) if answer.status.success() => String::from_utf8_lossy(&answer.stdout).into(),
        Ok(answer) => fail(String::from_utf8_lossy(&answer.stderr).trim()),
        Err(_) => fail("curl is not installed"),
    }
}

/// isle shows the last line of this.
fn fail(why: &str) -> ! {
    eprintln!("{why}");
    exit(1)
}
