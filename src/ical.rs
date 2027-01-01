//! Appointments as iCalendar writes them, and when they repeat.

use jiff::{
    Span, Timestamp, ToSpan,
    civil::{Date, DateTime, Weekday},
    tz::TimeZone,
};

use crate::render::Rgb;

/// One appointment, or one of the times that it repeats.
#[derive(Clone, Debug, PartialEq)]
pub struct Appointment {
    pub when: When,
    pub title: String,
    pub place: String,
    /// That of its calendar.
    pub color: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    /// Whole days, from the first to the last.
    Days(Date, Date),
    Time(Timestamp, Timestamp),
}

/// A point in time as it is written down.
#[derive(Clone, Debug)]
enum Moment {
    Day(Date),
    At(DateTime, TimeZone),
}

impl Moment {
    fn parse(params: &str, value: &str, here: &TimeZone) -> Option<Moment> {
        let value = value.trim();
        if value.len() == 8 {
            return value.parse().ok().map(Moment::Day);
        }
        if let Some(utc) = value.strip_suffix('Z') {
            return Some(Moment::At(utc.parse().ok()?, TimeZone::UTC));
        }
        let zone = params
            .split(';')
            .find_map(|p| p.strip_prefix("TZID="))
            .and_then(|name| zone(name.trim_matches('"')));
        Some(Moment::At(value.parse().ok()?, zone.unwrap_or_else(|| here.clone())))
    }

    /// The time on the clock where it was written.
    fn civil(&self) -> DateTime {
        match self {
            Moment::Day(day) => day.at(0, 0, 0, 0),
            Moment::At(at, _) => *at,
        }
    }

    /// The same kind of moment at another time on the clock.
    fn moved(&self, to: DateTime) -> Moment {
        match self {
            Moment::Day(_) => Moment::Day(to.date()),
            Moment::At(_, zone) => Moment::At(to, zone.clone()),
        }
    }

    fn stamp(&self) -> Option<Timestamp> {
        match self {
            Moment::Day(_) => None,
            Moment::At(at, zone) => zone.to_timestamp(*at).ok(),
        }
    }

    fn is(&self, other: &Moment) -> bool {
        match (self.stamp(), other.stamp()) {
            (Some(a), Some(b)) => a == b,
            _ => self.civil().date() == other.civil().date(),
        }
    }
}

/// Some programs put a path in front of the name.
fn zone(name: &str) -> Option<TimeZone> {
    let mut rest = name.trim_start_matches('/');
    loop {
        if let Ok(zone) = TimeZone::get(rest) {
            return Some(zone);
        }
        rest = rest.split_once('/')?.1;
    }
}

#[derive(Debug, Default)]
struct Raw {
    uid: String,
    start: Option<Moment>,
    end: Option<Moment>,
    length: Option<Span>,
    title: String,
    place: String,
    rule: Option<String>,
    more: Vec<Moment>,
    except: Vec<Moment>,
    /// The time of a repeated appointment that this one takes the place of.
    instead: Option<Moment>,
    cancelled: bool,
}

impl Raw {
    fn parse(text: &str, here: &TimeZone) -> Option<Raw> {
        let mut raw = Raw::default();
        let mut inside: Vec<&str> = Vec::new();
        // Long lines go on in the next one, after a space.
        let text = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
        for line in text.lines() {
            let Some((name, params, value)) = split(line) else { continue };
            match name.to_ascii_uppercase().as_str() {
                "BEGIN" => inside.push(value),
                "END" => _ = inside.pop(),
                // Reminders have times and texts of their own.
                _ if inside.last() != Some(&"VEVENT") => {}
                "UID" => raw.uid = value.into(),
                "DTSTART" => raw.start = Moment::parse(params, value, here),
                "DTEND" => raw.end = Moment::parse(params, value, here),
                "DURATION" => raw.length = value.parse().ok(),
                "SUMMARY" => raw.title = plain(value),
                "LOCATION" => raw.place = plain(value),
                "RRULE" => raw.rule = Some(value.into()),
                "RDATE" => {
                    raw.more.extend(value.split(',').filter_map(|v| Moment::parse(params, v, here)))
                }
                "EXDATE" => raw
                    .except
                    .extend(value.split(',').filter_map(|v| Moment::parse(params, v, here))),
                "RECURRENCE-ID" => raw.instead = Moment::parse(params, value, here),
                "STATUS" => raw.cancelled = value.eq_ignore_ascii_case("CANCELLED"),
                _ => {}
            }
        }
        raw.start.is_some().then_some(raw)
    }

    /// From one start to the end that belongs to it.
    fn when(&self, start: &Moment) -> Option<When> {
        let first = self.start.as_ref()?;
        if let Moment::Day(day) = start {
            let days = match (&self.end, self.length) {
                (Some(end), _) => (end.civil().date() - first.civil().date()).get_days(),
                (None, Some(length)) => length.get_days() + 7 * length.get_weeks(),
                _ => 1,
            };
            // The end is the day after the last.
            return Some(When::Days(*day, day.checked_add((days.max(1) - 1).days()).ok()?));
        }
        let from = start.stamp()?;
        let to = match (self.end.as_ref().and_then(Moment::stamp), self.length, start) {
            (Some(end), ..) => from.checked_add(end.duration_since(first.stamp()?)).ok()?,
            (None, Some(length), Moment::At(at, zone)) => {
                zone.to_timestamp(at.checked_add(length).ok()?).ok()?
            }
            _ => from,
        };
        Some(When::Time(from, to.max(from)))
    }

    /// All starts up to some day.
    fn starts(&self, until: Date) -> Vec<Moment> {
        let Some(start) = &self.start else { return Vec::new() };
        let rule = self.rule.as_ref().and_then(|rule| Rule::parse(rule, start));
        let mut all = match rule {
            Some(rule) => rule
                .days(start.civil(), until)
                .into_iter()
                .map(|day| start.moved(day.to_datetime(start.civil().time())))
                .collect(),
            None => vec![start.clone()],
        };
        all.extend(self.more.iter().cloned());
        all.retain(|at| !self.except.iter().any(|e| e.is(at)));
        all
    }
}

/// Name, parameters and value of a line.
fn split(line: &str) -> Option<(&str, &str, &str)> {
    let mut quoted = false;
    let colon = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some((name, params, value))
}

/// Text on one line, without the escapes.
fn plain(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') | None => out.push(' '),
                Some(c) => out.push(c),
            },
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

/// When something repeats. Only what calendars offer to choose: nothing by
/// week numbers, by days of the year, or several times a day.
#[derive(Debug)]
struct Rule {
    every: Every,
    step: i64,
    count: Option<usize>,
    until: Option<DateTime>,
    /// Weekdays, each with which one of the month or year, or 0 for all.
    weekdays: Vec<(i32, Weekday)>,
    days: Vec<i32>,
    months: Vec<i8>,
    /// Which ones of those in a month, week or year.
    places: Vec<i32>,
    week_start: Weekday,
}

impl Rule {
    fn parse(text: &str, start: &Moment) -> Option<Rule> {
        fn list<T: std::str::FromStr>(value: &str) -> Option<Vec<T>> {
            value.split(',').map(|v| v.trim_start_matches('+').parse().ok()).collect()
        }
        let mut rule = Rule {
            every: Every::Day,
            step: 1,
            count: None,
            until: None,
            weekdays: Vec::new(),
            days: Vec::new(),
            months: Vec::new(),
            places: Vec::new(),
            week_start: Weekday::Monday,
        };
        let mut known = false;
        for part in text.trim().split(';').filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => {
                    known = true;
                    rule.every = match value {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return None,
                    }
                }
                "INTERVAL" => rule.step = value.parse().ok().filter(|n| *n > 0)?,
                "COUNT" => rule.count = Some(value.parse().ok()?),
                "UNTIL" => {
                    rule.until = Some(match (Moment::parse("", value, &TimeZone::UTC)?, start) {
                        (Moment::Day(day), _) => day.at(23, 59, 59, 0),
                        (Moment::At(at, _), Moment::At(_, zone)) if value.ends_with('Z') => {
                            zone.to_datetime(TimeZone::UTC.to_timestamp(at).ok()?)
                        }
                        (Moment::At(at, _), _) => at,
                    })
                }
                "BYDAY" => {
                    for day in value.split(',') {
                        let (nth, name) = day.split_at_checked(day.len().checked_sub(2)?)?;
                        let nth = match nth.trim_start_matches('+') {
                            "" => 0,
                            nth => nth.parse().ok()?,
                        };
                        rule.weekdays.push((nth, weekday(name)?));
                    }
                }
                "BYMONTHDAY" => rule.days = list(value)?,
                "BYMONTH" => rule.months = list(value)?,
                "BYSETPOS" => rule.places = list(value)?,
                "WKST" => rule.week_start = weekday(value)?,
                _ => return None,
            }
        }
        known.then_some(rule)
    }

    /// All days from the start on which it happens, until some day.
    fn days(&self, start: DateTime, until: Date) -> Vec<Date> {
        let mut found = Vec::new();
        let first = start.date();
        for n in 0.. {
            let Some((from, mut days)) = self.round(first, n * self.step) else { break };
            if from > until || self.until.is_some_and(|until| from > until.date()) {
                break;
            }
            days.sort();
            days.dedup();
            if !self.places.is_empty() {
                let at = |place: &i32| match *place {
                    p @ 1.. => Some(p as usize - 1),
                    p => days.len().checked_add_signed(p as isize),
                };
                let mut some: Vec<Date> = self
                    .places
                    .iter()
                    .filter_map(at)
                    .filter_map(|i| days.get(i).copied())
                    .collect();
                some.sort();
                some.dedup();
                days = some;
            }
            for day in days.into_iter().filter(|day| *day >= first) {
                let over = self.until.is_some_and(|until| day.to_datetime(start.time()) > until);
                if over || day > until || self.count.is_some_and(|count| found.len() >= count) {
                    return found;
                }
                found.push(day);
            }
        }
        found
    }

    /// The days in one day, week, month or year, and the first day of that.
    fn round(&self, first: Date, n: i64) -> Option<(Date, Vec<Date>)> {
        let weekday = |day: Date| {
            self.weekdays.is_empty() || self.weekdays.iter().any(|(_, w)| *w == day.weekday())
        };
        let month = |day: Date| self.months.is_empty() || self.months.contains(&day.month());
        let (from, days) = match self.every {
            Every::Day => {
                let day = first.checked_add(n.days()).ok()?;
                let fits = self.days.is_empty() || self.days.iter().any(|d| is_day(day, *d));
                (day, if fits && weekday(day) { vec![day] } else { vec![] })
            }
            Every::Week => {
                let into = first.weekday().since(self.week_start) as i64;
                let from = first.checked_sub(into.days()).ok()?.checked_add(n.weeks()).ok()?;
                let fits = |day: &Date| match self.weekdays.is_empty() {
                    true => day.weekday() == first.weekday(),
                    false => weekday(*day),
                };
                (
                    from,
                    (0..7).filter_map(|i| from.checked_add(i.days()).ok()).filter(fits).collect(),
                )
            }
            Every::Month => {
                let from = first.first_of_month().checked_add(n.months()).ok()?;
                (from, self.in_month(from, first))
            }
            Every::Year => {
                let from = first.first_of_year().checked_add(n.years()).ok()?;
                let of_year = self.months.is_empty() && self.days.is_empty();
                let days = if of_year && !self.weekdays.is_empty() {
                    self.pick(from, from.days_in_year() as i64)
                } else if of_year {
                    let same = Date::new(from.year(), first.month(), first.day());
                    same.into_iter().collect()
                } else {
                    (0..12)
                        .filter_map(|m| from.checked_add(m.months()).ok())
                        .flat_map(|month| self.in_month(month, first))
                        .collect()
                };
                (from, days)
            }
        };
        Some((from, days.into_iter().filter(|day| month(*day)).collect()))
    }

    fn in_month(&self, from: Date, first: Date) -> Vec<Date> {
        let len = from.days_in_month();
        if self.days.is_empty() && !self.weekdays.is_empty() {
            return self.pick(from, len as i64);
        }
        let all = (1..=len).filter_map(|d| Date::new(from.year(), from.month(), d).ok());
        if self.days.is_empty() {
            return all.filter(|day| day.day() == first.day()).collect();
        }
        let weekday = |day: &Date| {
            self.weekdays.is_empty() || self.weekdays.iter().any(|(_, w)| *w == day.weekday())
        };
        all.filter(|day| self.days.iter().any(|d| is_day(*day, *d))).filter(weekday).collect()
    }

    /// The weekdays within so many days, each only the one that is asked for.
    fn pick(&self, from: Date, len: i64) -> Vec<Date> {
        let mut found = Vec::new();
        for (nth, name) in &self.weekdays {
            let first = (*name).since(from.weekday()) as i64;
            let same: Vec<i64> = (first..len).step_by(7).collect();
            let some = match *nth {
                0 => &same[..],
                n => {
                    let at = if n > 0 { n as i64 - 1 } else { same.len() as i64 + n as i64 };
                    let at = usize::try_from(at).unwrap_or(usize::MAX);
                    same.get(at..=at.min(same.len())).unwrap_or_default()
                }
            };
            found.extend(some.iter().filter_map(|i| from.checked_add(i.days()).ok()));
        }
        found
    }
}

/// Whether it is this day of its month, where -1 is the last.
fn is_day(day: Date, nth: i32) -> bool {
    let at = day.day() as i32;
    nth == at || nth == at - day.days_in_month() as i32 - 1
}

fn weekday(name: &str) -> Option<Weekday> {
    Some(match name {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

/// What one calendar has between two days. Times without a time zone are
/// meant `here`.
pub fn read(
    texts: &[String],
    color: Rgb,
    (from, until): (Date, Date),
    here: &TimeZone,
) -> Vec<Appointment> {
    let all: Vec<Raw> = texts.iter().filter_map(|text| Raw::parse(text, here)).collect();
    let moved: Vec<(&str, &Moment)> =
        all.iter().filter_map(|raw| Some((raw.uid.as_str(), raw.instead.as_ref()?))).collect();
    let mut found = Vec::new();
    for raw in all.iter().filter(|raw| !raw.cancelled) {
        for start in raw.starts(until) {
            let replaced = raw.instead.is_none()
                && moved.iter().any(|(uid, at)| *uid == raw.uid && at.is(&start));
            let Some(when) = raw.when(&start).filter(|_| !replaced) else { continue };
            let (first, last) = match when {
                When::Days(first, last) => (first, last),
                When::Time(a, b) => (here.to_datetime(a).date(), here.to_datetime(b).date()),
            };
            if last >= from && first <= until {
                let (title, place) = (raw.title.clone(), raw.place.clone());
                found.push(Appointment { when, title, place, color });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    const ANY: Rgb = Rgb(1, 2, 3);

    fn sofia() -> TimeZone {
        TimeZone::get("Europe/Sofia").unwrap()
    }

    fn event(lines: &str) -> String {
        format!("BEGIN:VEVENT\r\nUID:a\r\n{}\r\nEND:VEVENT\r\n", lines.replace('\n', "\r\n"))
    }

    /// Starts on the clock in Sofia, or the days.
    fn starts(texts: &[&str]) -> Vec<String> {
        let texts: Vec<String> = texts.iter().map(|t| event(t)).collect();
        let window = (date(2026, 1, 1), date(2028, 1, 1));
        let start = |a: Appointment| match a.when {
            When::Days(first, last) if first == last => first.to_string(),
            When::Days(first, last) => format!("{first}/{last}"),
            When::Time(a, b) => {
                let (a, b) = (sofia().to_datetime(a), sofia().to_datetime(b));
                format!("{}-{}", a.strftime("%Y-%m-%d %H:%M"), b.strftime("%H:%M"))
            }
        };
        read(&texts, ANY, window, &sofia()).into_iter().map(start).collect()
    }

    #[test]
    fn reads_times_in_any_zone() {
        let at = |lines| starts(&[lines]);
        let utc = "DTSTART:20270104T080000Z\nDTEND:20270104T094500Z";
        assert_eq!(at(utc), ["2027-01-04 10:00-11:45"]);
        let zone = "DTSTART;TZID=Europe/Amsterdam:20270104T090000\nDURATION:PT1H45M";
        assert_eq!(at(zone), ["2027-01-04 10:00-11:45"]);
        let path = "DTSTART;TZID=\"/a.net/Tzfile/Europe/Amsterdam\":20270104T090000";
        assert_eq!(at(path), ["2027-01-04 10:00-10:00"]);
        assert_eq!(at("DTSTART;TZID=Nowhere:20270104T090000"), ["2027-01-04 09:00-09:00"]);
        assert_eq!(at("DTSTART;VALUE=DATE:20270104\nDTEND;VALUE=DATE:20270105"), ["2027-01-04"]);
        assert_eq!(
            at("DTSTART;VALUE=DATE:20270104\nDTEND;VALUE=DATE:20270107"),
            ["2027-01-04/2027-01-06"]
        );
        assert_eq!(at("DTSTART;VALUE=DATE:20270104"), ["2027-01-04"]);
        assert_eq!(at("DTSTART:20270104T080000Z\nSTATUS:CANCELLED"), [""; 0]);
        assert_eq!(at("DTSTART:20240104T080000Z"), [""; 0], "long ago");
        assert_eq!(at("SUMMARY:no start"), [""; 0]);
    }

    #[test]
    fn reads_text_but_not_that_of_reminders() {
        let text = event(
            "DTSTART:20270104T080000Z\nSUMMARY;LANGUAGE=\"a:b\":Algebra\\, part\\n two \n and more\n\
             LOCATION:HG 2\\;14\nBEGIN:VALARM\nSUMMARY:reminder\nDTSTART:20300101T000000Z\nEND:VALARM",
        );
        let found = read(&[text], ANY, (date(2027, 1, 1), date(2027, 2, 1)), &sofia());
        assert_eq!((found.len(), &*found[0].title), (1, "Algebra, part two and more"));
        assert_eq!(found[0].place, "HG 2;14");
    }

    #[test]
    fn repeats_at_the_same_time_on_the_clock() {
        // The clocks change on 28 March 2027.
        let weekly = "DTSTART;TZID=Europe/Amsterdam:20270315T090000\nDURATION:PT1H\n\
                      RRULE:FREQ=WEEKLY;COUNT=3";
        assert_eq!(
            starts(&[weekly]),
            ["2027-03-15 10:00-11:00", "2027-03-22 10:00-11:00", "2027-03-29 10:00-11:00"]
        );
        let until = "DTSTART;TZID=Europe/Amsterdam:20270315T090000\n\
                     RRULE:FREQ=WEEKLY;UNTIL=20270322T080000Z";
        assert_eq!(starts(&[until]).len(), 2, "the last one is at the very end");
        let until = until.replace("T080000Z", "T075959Z");
        assert_eq!(starts(&[&until]).len(), 1);
    }

    #[test]
    fn leaves_out_and_moves_single_ones() {
        let all = "DTSTART;TZID=Europe/Sofia:20270104T090000\nRRULE:FREQ=DAILY;COUNT=4\n\
                   EXDATE;TZID=Europe/Sofia:20270105T090000\nRDATE:20270110T070000Z";
        let moved = "RECURRENCE-ID:20270106T070000Z\nDTSTART;TZID=Europe/Sofia:20270106T150000";
        assert_eq!(
            starts(&[all, moved]),
            [
                "2027-01-04 09:00-09:00",
                "2027-01-07 09:00-09:00",
                "2027-01-10 09:00-09:00",
                "2027-01-06 15:00-15:00"
            ]
        );
        // One that is cancelled is gone altogether.
        let cancelled = format!("{moved}\nSTATUS:CANCELLED");
        assert_eq!(starts(&[all, &cancelled]).len(), 3);
    }

    #[test]
    fn a_rule_it_does_not_know_happens_once() {
        for rule in
            ["FREQ=HOURLY", "FREQ=YEARLY;BYWEEKNO=3", "COUNT=3", "FREQ=DAILY;INTERVAL=0", "x"]
        {
            let text = format!("DTSTART:20270104T080000Z\nRRULE:{rule}");
            assert_eq!(starts(&[&text]).len(), 1, "{rule}");
        }
    }

    /// Days by another program, from a file with a line for each rule: the
    /// start, the rule, the last day to look at, and the days.
    #[test]
    #[ignore = "needs a file from contrib/rules.py in ISLE_RULES"]
    fn agrees_with_another_program() {
        let text = std::fs::read_to_string(std::env::var("ISLE_RULES").unwrap()).unwrap();
        let (mut count, mut wrong) = (0, Vec::new());
        for line in text.lines() {
            let [start, rule, until, days] =
                line.split('|').collect::<Vec<_>>().try_into().unwrap();
            let start = Moment::At(start.parse().unwrap(), TimeZone::UTC);
            let parsed = Rule::parse(rule, &start).unwrap_or_else(|| panic!("cannot read {rule}"));
            let found = parsed.days(start.civil(), until.parse().unwrap());
            let found: Vec<String> = found.iter().map(Date::to_string).collect();
            if found.join(",") != days {
                wrong.push(format!("{} {rule}\n  {found:?}\n  {days}", start.civil()));
            }
            count += 1;
        }
        assert!(count > 1000, "only {count} rules");
        let some = wrong.iter().take(8).cloned().collect::<Vec<_>>().join("\n");
        assert!(wrong.is_empty(), "{} of {count} are wrong:\n{some}", wrong.len());
    }
}
