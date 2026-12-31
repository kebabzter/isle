use std::{collections::HashMap, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Use {
    /// Launch count, fading over time.
    weight: f64,
    /// Unix time of the last launch.
    at: i64,
}

const HALF_LIFE: f64 = 14.0 * 24.0 * 3600.0;

/// How often and how recently things were launched.
#[derive(Debug, Default)]
pub struct History {
    path: Option<PathBuf>,
    uses: HashMap<String, Use>,
}

impl History {
    pub fn load(path: PathBuf) -> Self {
        let uses = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                eprintln!("isle: ignoring unreadable history {}: {e}", path.display());
                HashMap::new()
            }),
            Err(_) => HashMap::new(),
        };
        History { path: Some(path), uses }
    }

    pub fn weight(&self, key: &str, now: i64) -> f64 {
        self.uses.get(key).map_or(0.0, |u| {
            let age = (now - u.at).max(0) as f64;
            u.weight * 0.5f64.powf(age / HALF_LIFE)
        })
    }

    /// Unix time when something was last launched, or 0.
    pub fn last(&self, key: &str) -> i64 {
        self.uses.get(key).map_or(0, |u| u.at)
    }

    pub fn record(&mut self, key: &str, now: i64) {
        let weight = self.weight(key, now) + 1.0;
        self.uses.insert(key.to_owned(), Use { weight, at: now });
        if let Err(e) = self.save() {
            eprintln!("isle: cannot save launch history: {e}");
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // Rename into place, so a crash never leaves half a file.
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(&self.uses)?)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_grows_with_use_and_fades_with_time() {
        let mut h = History::default();
        h.record("a", 0);
        h.record("a", 0);
        h.record("b", 0);
        assert!(h.weight("a", 0) > h.weight("b", 0));
        assert!((h.weight("a", HALF_LIFE as i64) - 1.0).abs() < 1e-9);
        assert_eq!(h.weight("never", 0), 0.0);
    }

    #[test]
    fn survives_a_restart_and_a_broken_file() {
        let path = std::env::temp_dir().join(format!("isle-hist-{}/h.json", std::process::id()));
        History::load(path.clone()).record("a", 5);
        assert_eq!(History::load(path.clone()).weight("a", 5), 1.0);
        fs::write(&path, "{ nope").unwrap();
        assert_eq!(History::load(path.clone()).weight("a", 5), 0.0);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
