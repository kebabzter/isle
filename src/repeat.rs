//! Keys that are held down.
//!
//! The toolkit could do this too, with a timer in the event loop. But it does not
//! forget that timer once it has run out, and takes it away when the keyboard
//! goes, as before the computer sleeps. That happens while the loop is busy, which
//! ends the program. And a key that was still down then goes on forever.

use std::time::{Duration, Instant};

use smithay_client_toolkit::seat::keyboard::{KeyEvent, RepeatInfo};
use wayland_client::{Proxy, protocol::wl_surface::WlSurface};

/// Repeats the last key until it is released.
pub struct Repeat {
    info: RepeatInfo,
    /// Where the keys go.
    surface: Option<WlSurface>,
    /// The key that is down, and when it counts as pressed again.
    held: Option<(KeyEvent, Instant)>,
}

impl Default for Repeat {
    fn default() -> Self {
        Repeat { info: RepeatInfo::Disable, surface: None, held: None }
    }
}

impl Repeat {
    /// How fast, which the compositor says. It may also do all of it itself.
    pub fn set(&mut self, info: RepeatInfo) {
        self.info = info;
        if matches!(info, RepeatInfo::Disable) {
            self.held = None;
        }
    }

    pub fn enter(&mut self, surface: &WlSurface) {
        self.surface = Some(surface.clone());
        self.held = None;
    }

    /// The keys go somewhere else, or the keyboard is gone.
    pub fn leave(&mut self) {
        self.surface = None;
        self.stop();
    }

    /// Until the next key.
    pub fn stop(&mut self) {
        self.held = None;
    }

    pub fn press(&mut self, event: &KeyEvent, now: Instant) {
        // One holds Shift to change other keys, and not to have it many times.
        if event.keysym.is_modifier_key() {
            return;
        }
        if let RepeatInfo::Repeat { delay, .. } = self.info {
            self.held = Some((event.clone(), now + Duration::from_millis(delay.into())));
        }
    }

    pub fn release(&mut self, code: u32) {
        self.held.take_if(|(event, _)| event.raw_code == code);
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.held.as_ref().map(|(_, at)| *at)
    }

    /// The key that is down, if it is time for it again.
    pub fn due(&mut self, now: Instant) -> Option<KeyEvent> {
        // Nobody tells about the release if the surface went away in between.
        if self.surface.as_ref().is_some_and(|surface| !surface.is_alive()) {
            self.leave();
        }
        let RepeatInfo::Repeat { rate, .. } = self.info else { return None };
        let (event, at) = self.held.as_mut().filter(|(_, at)| now >= *at)?;
        *at = now + Duration::from_secs(1) / rate.get();
        Some(event.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use smithay_client_toolkit::seat::keyboard::Keysym;

    use super::*;

    fn key(raw_code: u32, keysym: Keysym) -> KeyEvent {
        KeyEvent { time: 0, raw_code, keysym, utf8: None }
    }

    /// 25 times a second, after 600 ms.
    fn usual() -> Repeat {
        let mut repeat = Repeat::default();
        repeat.set(RepeatInfo::Repeat { rate: NonZeroU32::new(25).unwrap(), delay: 600 });
        repeat
    }

    /// How often a key comes again within this many milliseconds.
    fn count(repeat: &mut Repeat, from: Instant, ms: u64) -> usize {
        (0..=ms).filter(|ms| repeat.due(from + Duration::from_millis(*ms)).is_some()).count()
    }

    #[test]
    fn repeats_until_the_release() {
        let (mut repeat, now) = (usual(), Instant::now());
        assert_eq!(repeat.deadline(), None);
        repeat.press(&key(33, Keysym::f), now);
        assert_eq!(repeat.deadline(), Some(now + Duration::from_millis(600)));
        assert_eq!(count(&mut repeat, now, 599), 0);
        assert_eq!(count(&mut repeat, now, 1000), 11);
        // Another one was let go.
        repeat.release(34);
        assert!(repeat.deadline().is_some());
        repeat.release(33);
        assert_eq!((repeat.deadline(), count(&mut repeat, now, 5000)), (None, 0));
    }

    #[test]
    fn the_last_key_counts_but_not_shift() {
        let (mut repeat, now) = (usual(), Instant::now());
        repeat.press(&key(33, Keysym::f), now);
        repeat.press(&key(34, Keysym::g), now);
        repeat.press(&key(42, Keysym::Shift_L), now);
        let later = now + Duration::from_millis(600);
        assert_eq!(repeat.due(later).map(|event| event.raw_code), Some(34));
    }

    #[test]
    fn stops_when_the_keyboard_goes() {
        let (mut repeat, now) = (usual(), Instant::now());
        repeat.press(&key(33, Keysym::f), now);
        repeat.leave();
        assert_eq!(count(&mut repeat, now, 5000), 0);
        // And if the compositor repeats keys itself.
        repeat.press(&key(33, Keysym::f), now);
        repeat.set(RepeatInfo::Disable);
        repeat.press(&key(34, Keysym::g), now);
        assert_eq!((repeat.deadline(), count(&mut repeat, now, 5000)), (None, 0));
    }
}
