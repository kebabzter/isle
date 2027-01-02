//! How people write times and weeks where they live.

use jiff::{
    ToSpan,
    civil::{Date, DateTime, Weekday},
};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "i64")]
pub enum Hours {
    Twelve,
    #[default]
    TwentyFour,
}

impl TryFrom<i64> for Hours {
    type Error = &'static str;

    fn try_from(hours: i64) -> Result<Self, Self::Error> {
        match hours {
            12 => Ok(Hours::Twelve),
            24 => Ok(Hours::TwentyFour),
            _ => Err("needs 12 or 24"),
        }
    }
}

/// The day that a week starts on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    #[default]
    Monday,
    Sunday,
    Saturday,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Habits {
    pub hours: Hours,
    pub week: WeekStart,
}

impl Habits {
    /// The time it is now. Whoever looks at a clock knows which half of the day
    /// it is.
    pub fn now(&self, at: DateTime) -> String {
        let format = if self.hours == Hours::Twelve { "%-I:%M" } else { "%H:%M" };
        at.strftime(format).to_string()
    }

    /// Any other time.
    pub fn time(&self, at: DateTime) -> String {
        let format = if self.hours == Hours::Twelve { "%-I:%M%P" } else { "%H:%M" };
        at.strftime(format).to_string()
    }

    /// A time that takes up as much room as any.
    pub fn longest(&self) -> &'static str {
        if self.hours == Hours::Twelve { "12:30pm" } else { "12:30" }
    }

    fn first(&self) -> Weekday {
        match self.week {
            WeekStart::Monday => Weekday::Monday,
            WeekStart::Sunday => Weekday::Sunday,
            WeekStart::Saturday => Weekday::Saturday,
        }
    }

    /// The days of a week by name.
    pub fn week(&self) -> impl Iterator<Item = &'static str> {
        let names = ["mo", "tu", "we", "th", "fr", "sa", "su"];
        names.into_iter().cycle().skip(self.first().to_monday_zero_offset() as usize).take(7)
    }

    /// Days before the first of the month in its first week.
    fn lead(&self, month: Date) -> i64 {
        month.first_of_month().weekday().since(self.first()).into()
    }

    /// Weeks that a month touches.
    pub fn weeks(&self, month: Date) -> usize {
        (self.lead(month) as usize + month.days_in_month() as usize).div_ceil(7)
    }

    /// All days from the start of the week with the first of the month.
    pub fn days(&self, month: Date) -> impl Iterator<Item = Date> {
        let start = month.first_of_month().saturating_sub(self.lead(month).days());
        (0..).map(move |i: i64| start.saturating_add(i.days()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_calendar_covers_the_month() {
        let of = |week| Habits { week, ..Habits::default() };
        // 1 December 2026 is a Tuesday.
        for (week, first, names) in [
            (WeekStart::Monday, date(2026, 11, 30), ["mo", "tu", "we", "th", "fr", "sa", "su"]),
            (WeekStart::Sunday, date(2026, 11, 29), ["su", "mo", "tu", "we", "th", "fr", "sa"]),
            (WeekStart::Saturday, date(2026, 11, 28), ["sa", "su", "mo", "tu", "we", "th", "fr"]),
        ] {
            let shown: Vec<_> = of(week).days(date(2026, 12, 31)).take(35).collect();
            assert_eq!(shown[0], first);
            assert_eq!(of(week).week().collect::<Vec<_>>(), names);
            for (day, name) in shown.iter().zip(names) {
                assert!(day.strftime("%a").to_string().to_lowercase().starts_with(name));
            }
        }
        for (month, monday, sunday) in [
            (date(2026, 12, 31), 5, 5),
            // Starts on a Monday and has 28 days.
            (date(2027, 2, 10), 4, 5),
            // Starts on a Sunday.
            (date(2026, 11, 1), 6, 5),
        ] {
            let weeks = [of(WeekStart::Monday).weeks(month), of(WeekStart::Sunday).weeks(month)];
            assert_eq!(weeks, [monday, sunday], "{month}");
        }
    }

    #[test]
    fn times_are_written_either_way() {
        let (day, half) = (Habits::default(), Habits { hours: Hours::Twelve, ..Habits::default() });
        for (hour, minute, in_24, now, time) in [
            (0, 5, "00:05", "12:05", "12:05am"),
            (9, 30, "09:30", "9:30", "9:30am"),
            (12, 0, "12:00", "12:00", "12:00pm"),
            (18, 42, "18:42", "6:42", "6:42pm"),
        ] {
            let at = date(2026, 12, 31).at(hour, minute, 0, 0);
            assert_eq!([day.now(at), day.time(at)], [in_24, in_24]);
            assert_eq!([half.now(at), half.time(at)], [now, time]);
            assert!(half.time(at).len() <= half.longest().len());
        }
    }
}
