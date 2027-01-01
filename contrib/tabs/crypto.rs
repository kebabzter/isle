//! A tab for isle with the price of coins, and how it changed in a day. Pick
//! yours, then build it into the folder for tabs:
//!
//!     mkdir -p ~/.config/isle/tabs
//!     rustc -O crypto.rs -o ~/.config/isle/tabs/crypto.1m
//!
//! The data is from https://exchange.coinbase.com, which needs no account.

use std::process::{Command, exit};

const COINS: [&str; 3] = ["BTC", "ETH", "SOL"];
const CURRENCY: &str = "USD";

const RESET: &str = "\x1b[0m";
const BRIGHT: &str = "\x1b[1m";
const GREEN: &str = "\x1b[32m";
const RED: &str = "\x1b[31m";

fn main() {
    for coin in COINS {
        let prices = last_day(coin);
        let (Some(first), Some(last)) = (prices.first(), prices.last()) else {
            fail(&format!("there are no prices for {coin}"));
        };
        let change = (last / first - 1.0) * 100.0;
        let color = if change < 0.0 { RED } else { GREEN };
        // A line of a tab is 34 wide: 4 + 10 + 8, and 12 for the chart.
        println!(
            "{BRIGHT}{:<4}{RESET}{:>10}{color}{:>8}{:>12}{RESET}",
            coin.to_lowercase(),
            money(*last),
            format!("{change:+.1}%"),
            chart(&prices),
        );
    }
}

/// What a coin was worth in each of the last hours, the oldest first.
fn last_day(coin: &str) -> Vec<f64> {
    let url = format!(
        "https://api.exchange.coinbase.com/products/{coin}-{CURRENCY}/candles?granularity=3600"
    );
    // [[time, low, high, open, close, volume], ...], the newest first.
    let answer = get(&url);
    let hours = answer.trim_matches(['[', ']', '\n']).split("],[").take(24);
    let mut prices: Vec<f64> =
        hours.filter_map(|hour| hour.split(',').nth(4)?.parse().ok()).collect();
    prices.reverse();
    prices
}

/// One bar for every other hour. A full one would touch the line above.
fn chart(prices: &[f64]) -> String {
    let low = prices.iter().copied().fold(f64::MAX, f64::min);
    let high = prices.iter().copied().fold(f64::MIN, f64::max);
    let bar = |price: &f64| {
        let level = (price - low) / (high - low).max(f64::MIN_POSITIVE) * 6.0;
        ['▁', '▂', '▃', '▄', '▅', '▆', '▇'][level.round() as usize]
    };
    prices.iter().rev().step_by(2).take(10).map(bar).collect::<Vec<_>>().iter().rev().collect()
}

/// As in 97,412 or 0.3215.
fn money(price: f64) -> String {
    if price < 10.0 {
        return format!("{price:.4}");
    }
    let digits = format!("{price:.0}");
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn get(url: &str) -> String {
    let curl = Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--max-time", "5", url])
        .output();
    match curl {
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
