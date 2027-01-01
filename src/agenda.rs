//! What is planned, sorted by day.

use std::{collections::BTreeMap, rc::Rc};

use jiff::{
    ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};

use crate::{
    ical::{Appointment, When},
    render::Rgb,
};

/// An appointment as the clock on the wall has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub from: DateTime,
    /// The first moment after it.
    pub to: DateTime,
    /// It takes whole days, so the times say nothing.
    pub all_day: bool,
    pub title: String,
    pub place: String,
    /// That of its calendar.
    pub color: Rgb,
}

impl Plan {
    fn new(a: &Appointment, zone: &TimeZone) -> Plan {
        let midnight = |day: Date| day.at(0, 0, 0, 0);
        let (from, to, all_day) = match a.when {
            When::Days(first, last) => {
                (midnight(first), midnight(last.saturating_add(1.day())), true)
            }
            When::Time(from, to) => (zone.to_datetime(from), zone.to_datetime(to), false),
        };
        // The clock may have been turned back in between.
        let to = to.max(from);
        Plan { from, to, all_day, title: a.title.clone(), place: a.place.clone(), color: a.color }
    }

    pub fn is_over(&self, now: DateTime) -> bool {
        self.to <= now
    }

    /// The last day it touches. One that ends at midnight is over by then.
    fn last(&self) -> Date {
        let midnight = self.to.date().at(0, 0, 0, 0);
        if self.to == midnight && self.to > self.from {
            self.to.date().saturating_sub(1.day())
        } else {
            self.to.date()
        }
    }
}

#[derive(Debug)]
pub struct Agenda {
    all: Vec<Appointment>,
    zone: TimeZone,
    days: BTreeMap<Date, Vec<Rc<Plan>>>,
}

impl Default for Agenda {
    fn default() -> Self {
        Agenda { all: Vec::new(), zone: TimeZone::UTC, days: BTreeMap::new() }
    }
}

impl Agenda {
    pub fn set(&mut self, all: Vec<Appointment>) {
        self.all = all;
        self.sort();
    }

    /// The laptop may travel.
    pub fn set_zone(&mut self, zone: &TimeZone) {
        if *zone != self.zone {
            self.zone = zone.clone();
            self.sort();
        }
    }

    fn sort(&mut self) {
        /// Nothing useful takes longer than this many days.
        const LONGEST: i64 = 400;
        self.days.clear();
        for appointment in &self.all {
            let plan = Rc::new(Plan::new(appointment, &self.zone));
            let (first, last) = (plan.from.date(), plan.last());
            for day in (0..LONGEST).map(|i| first.saturating_add(i.days())) {
                if day > last {
                    break;
                }
                self.days.entry(day).or_default().push(plan.clone());
            }
        }
        for plans in self.days.values_mut() {
            plans.sort_by(|a, b| {
                let key = |p: &Plan| (!p.all_day, p.from, p.to);
                key(a).cmp(&key(b)).then_with(|| a.title.cmp(&b.title))
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.days.is_empty()
    }

    /// What there is on a day: first what takes all of it, then by time.
    pub fn on(&self, day: Date) -> &[Rc<Plan>] {
        self.days.get(&day).map_or(&[], Vec::as_slice)
    }

    /// The first day from now on with something that is not over yet.
    pub fn next(&self, now: DateTime) -> Option<Date> {
        let mut days = self.days.range(now.date()..);
        days.find(|(_, plans)| plans.iter().any(|p| !p.is_over(now))).map(|(day, _)| *day)
    }

    /// The first day of a month with something on it.
    pub fn first_in(&self, month: Date) -> Option<Date> {
        let days = month.first_of_month()..=month.last_of_month();
        self.days.range(days).next().map(|(day, _)| *day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    fn timed(title: &str, from: DateTime, to: DateTime) -> Appointment {
        let at = |t| zone("Europe/Amsterdam").to_timestamp(t).unwrap();
        appointment(title, When::Time(at(from), at(to)))
    }

    fn appointment(title: &str, when: When) -> Appointment {
        Appointment { when, title: title.into(), place: String::new(), color: Rgb(0, 0, 0) }
    }

    fn agenda(all: Vec<Appointment>) -> Agenda {
        let mut agenda = Agenda::default();
        agenda.set_zone(&zone("Europe/Amsterdam"));
        agenda.set(all);
        agenda
    }

    fn titles(agenda: &Agenda, day: Date) -> Vec<&str> {
        agenda.on(day).iter().map(|p| &*p.title).collect()
    }

    #[test]
    fn sorts_by_day_and_time() {
        let day = date(2027, 1, 4);
        let next = date(2027, 1, 5);
        let a = agenda(vec![
            timed("late", day.at(13, 45, 0, 0), day.at(15, 30, 0, 0)),
            timed("night", day.at(22, 0, 0, 0), next.at(2, 0, 0, 0)),
            timed("evening", day.at(20, 0, 0, 0), next.at(0, 0, 0, 0)),
            timed("early", day.at(9, 0, 0, 0), day.at(10, 0, 0, 0)),
            appointment("trip", When::Days(day, next)),
            timed("moment", next.at(0, 0, 0, 0), next.at(0, 0, 0, 0)),
        ]);
        assert_eq!(titles(&a, day), ["trip", "early", "late", "evening", "night"]);
        assert_eq!(titles(&a, next), ["trip", "night", "moment"]);
        assert!(a.on(date(2027, 1, 6)).is_empty());
    }

    #[test]
    fn finds_the_next_day_with_something_left() {
        let (day, later) = (date(2027, 1, 4), date(2027, 2, 9));
        let a = agenda(vec![
            timed("one", day.at(9, 0, 0, 0), day.at(10, 0, 0, 0)),
            timed("two", later.at(9, 0, 0, 0), later.at(10, 0, 0, 0)),
        ]);
        assert_eq!(a.next(date(2027, 1, 1).at(12, 0, 0, 0)), Some(day));
        assert_eq!(a.next(day.at(9, 59, 0, 0)), Some(day), "still on");
        assert_eq!(a.next(day.at(10, 0, 0, 0)), Some(later));
        assert_eq!(a.next(later.at(10, 0, 0, 0)), None);
        assert_eq!(a.first_in(date(2027, 2, 20)), Some(later));
        assert_eq!(a.first_in(date(2027, 3, 1)), None);
    }

    #[test]
    fn follows_the_laptop_to_another_time_zone() {
        let day = date(2027, 1, 4);
        let mut a = agenda(vec![
            timed("party", day.at(23, 30, 0, 0), day.at(23, 45, 0, 0)),
            appointment("holiday", When::Days(day, day)),
        ]);
        a.set_zone(&zone("Europe/Sofia"));
        assert_eq!(titles(&a, day), ["holiday"], "whole days stay where they are");
        assert_eq!(titles(&a, date(2027, 1, 5)), ["party"]);
        assert_eq!(a.on(date(2027, 1, 5))[0].from.hour(), 0);
    }
}
