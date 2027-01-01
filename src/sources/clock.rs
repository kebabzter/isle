//! Says when a minute has passed, by the clock on the wall. That also goes for
//! the time asleep, which ordinary timers leave out.

use anyhow::Result;
use rustix::{
    io::{Errno, read},
    time::{
        ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec,
        clock_gettime, timerfd_create, timerfd_settime,
    },
};

use super::{Tx, watch};
use crate::state::Event;

pub fn start(tx: Tx) {
    watch("clock", move || each_minute(|| Ok(tx.send(Event::Minute)?)));
}

/// Call this at the start of every minute, and when the clock was set.
pub fn each_minute(mut tell: impl FnMut() -> Result<()>) -> Result<()> {
    let timer = timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC)?;
    loop {
        let now = clock_gettime(ClockId::Realtime).tv_sec;
        let next = Timespec { tv_sec: now - now.rem_euclid(60) + 60, tv_nsec: 0 };
        let once = Itimerspec { it_interval: Timespec { tv_sec: 0, tv_nsec: 0 }, it_value: next };
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        timerfd_settime(&timer, flags, &once)?;
        match read(&timer, &mut [0; 8]) {
            // Somebody set the clock, or it was asleep.
            Ok(_) | Err(Errno::CANCELED) => tell()?,
            Err(Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}
