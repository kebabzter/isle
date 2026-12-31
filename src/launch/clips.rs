//! What was copied lately. It stays in memory and is gone when isle quits.

use std::sync::Arc;

use super::{Entry, Target};
use crate::notes::{age, line};

const MOST: usize = 100;
/// Bytes of all of them together.
const ROOM: usize = 4 << 20;
/// Characters that the search looks at.
const SEARCHED: usize = 2000;

#[derive(Default)]
pub struct Clips {
    /// The newest first.
    list: Vec<Clip>,
    count: u64,
    /// Whether the newest is what the clipboard holds.
    live: bool,
}

struct Clip {
    text: Arc<str>,
    /// In Unix time.
    at: i64,
    key: String,
}

impl Clips {
    /// Copying something again moves it to the front.
    pub fn add(&mut self, text: Arc<str>, now: i64) {
        if text.trim().is_empty() {
            return;
        }
        self.live = true;
        self.list.retain(|c| c.text != text);
        self.count += 1;
        self.list.insert(0, Clip { text, at: now, key: format!("clip:{}", self.count) });
        self.list.truncate(MOST);
        let mut size = 0;
        self.list.retain(|c| {
            size += c.text.len();
            size <= ROOM
        });
    }

    pub fn remove(&mut self, key: &str) {
        if self.list.first().is_some_and(|c| c.key == key) {
            // The clipboard still has it, but the list does not.
            self.live = false;
        }
        self.list.retain(|c| c.key != key);
    }

    /// Something was copied that is not kept here.
    pub fn pass(&mut self) {
        self.live = false;
    }

    /// Password managers empty the clipboard after a while. What they had put
    /// there should not stay here either.
    pub fn blank(&mut self) {
        if std::mem::take(&mut self.live) && !self.list.is_empty() {
            self.list.remove(0);
        }
    }

    pub fn entries(&self, now: i64) -> Vec<Entry> {
        self.list.iter().map(|clip| convert(clip, now)).collect()
    }
}

fn convert(Clip { text, at, key }: &Clip, now: i64) -> Entry {
    let start: String = text.trim_start().chars().take(SEARCHED).collect();
    let more = text.trim().lines().count().saturating_sub(1);
    let lines = if more > 0 { format!("+{more} lines  ") } else { String::new() };
    Entry {
        key: key.clone(),
        title: line(start.lines().next().unwrap_or_default()),
        detail: format!("{lines}{}", age(*at, now)),
        keywords: start,
        target: Target::Copy(text.clone()),
        ..Entry::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_text_once() {
        let mut clips = Clips::default();
        for (at, text) in ["one", "  two\nlines\n", "one", " \n"].into_iter().enumerate() {
            clips.add(text.into(), at as i64 * 60);
        }
        let shown: Vec<_> = clips.entries(180).into_iter().map(|e| (e.title, e.detail)).collect();
        assert_eq!(shown, [("one".into(), "1m".into()), ("two".into(), "+1 lines  2m".into())]);
        let newest = clips.entries(0)[0].key.clone();
        clips.remove(&newest);
        assert_eq!(clips.entries(0)[0].title, "two");
        clips.add("a secret".into(), 0);
        clips.blank();
        clips.blank();
        assert_eq!(clips.entries(0).len(), 1);
        clips.add("taken out by hand".into(), 0);
        let newest = clips.entries(0)[0].key.clone();
        clips.remove(&newest);
        clips.blank();
        assert_eq!(clips.entries(0).len(), 1);
        // Nothing of this was in the list.
        clips.add("three".into(), 0);
        clips.pass();
        clips.blank();
        assert_eq!(clips.entries(0).len(), 2);
        (0..300).for_each(|n| clips.add(n.to_string().into(), 0));
        assert_eq!((clips.entries(0).len(), &*clips.entries(0)[0].title), (MOST, "299"));
        clips.add("x".repeat(ROOM - 10).into(), 0);
        assert_eq!(clips.entries(0).len(), 4);
    }
}
