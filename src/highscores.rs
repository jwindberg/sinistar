//! Persistent Hall of Fame high score table for Sinistar.

#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct HighScoreEntry {
    pub initials: String,
    pub score: u32,
    pub zone: u32,
}

pub struct HighScores {
    pub entries: Vec<HighScoreEntry>,
}

impl HighScores {
    fn default_entries() -> Vec<HighScoreEntry> {
        // Authentic 1983 Williams Sinistar dev team defaults
        vec![
            HighScoreEntry { initials: "SAM".into(), score: 40_000, zone: 4 }, // Sam Dicker
            HighScoreEntry { initials: "NOH".into(), score: 35_000, zone: 4 }, // Noah Falstein
            HighScoreEntry { initials: "RJM".into(), score: 30_000, zone: 3 }, // RJ Mical
            HighScoreEntry { initials: "RCW".into(), score: 25_000, zone: 3 }, // Richard Witt
            HighScoreEntry { initials: "JRN".into(), score: 20_000, zone: 2 }, // John Newcomer
            HighScoreEntry { initials: "JCH".into(), score: 15_000, zone: 2 }, // Jack Haeger
            HighScoreEntry { initials: "MKM".into(), score: 12_000, zone: 2 }, // Mike Metz
            HighScoreEntry { initials: "KFL".into(), score: 10_000, zone: 1 }, // Ken Lantz
        ]
    }

    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        let mut p = PathBuf::from(home);
        p.push(".config");
        p.push("sinistar");
        p.push("highscores.txt");
        Some(p)
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self { entries: Self::default_entries() };
        };
        let Ok(text) = fs::read_to_string(path) else {
            return Self { entries: Self::default_entries() };
        };
        let mut entries = Vec::new();
        for line in text.lines() {
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() >= 3 {
                if let (Ok(score), Ok(zone)) = (parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
                    let initials: String = parts[0]
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
                        .take(3)
                        .collect();
                    entries.push(HighScoreEntry {
                        initials: if initials.is_empty() { "AAA".into() } else { initials },
                        score,
                        zone,
                    });
                }
            }
        }
        if entries.is_empty() {
            entries = Self::default_entries();
        }
        entries.sort_by(|a, b| b.score.cmp(&a.score));
        entries.truncate(10);
        Self { entries }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = String::new();
        for e in &self.entries {
            out.push_str(&format!("{},{},{}\n", e.initials, e.score, e.zone));
        }
        let _ = fs::write(path, out);
    }

    pub fn qualifies(&self, score: u32) -> bool {
        if score == 0 {
            return false;
        }
        self.entries.len() < 10 || self.entries.last().is_some_and(|e| score > e.score)
    }

    pub fn insert(&mut self, initials: String, score: u32, zone: u32) {
        self.entries.push(HighScoreEntry {
            initials,
            score,
            zone,
        });
        self.entries.sort_by(|a, b| b.score.cmp(&a.score));
        self.entries.truncate(10);
        self.save();
    }

    pub fn top_score(&self) -> u32 {
        self.entries.first().map_or(0, |e| e.score)
    }
}
