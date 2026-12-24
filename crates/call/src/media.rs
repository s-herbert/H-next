//! Local silent video follows monotonic time, independently of speech.
#[derive(Clone, Copy, Debug, Default)]
pub struct Deck {
    generation: u64,
    pts: u64,
    playing_since: Option<u64>,
    held: bool,
    resume: bool,
}
impl Deck {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn position(&self, now: u64) -> u64 {
        self.pts
            .saturating_add(self.playing_since.map_or(0, |t| now.saturating_sub(t)))
    }
    pub fn play(&mut self, now: u64) {
        if self.held {
            self.resume = true;
        } else {
            self.playing_since.get_or_insert(now);
        }
    }
    pub fn pause(&mut self, now: u64) {
        self.pts = self.position(now);
        self.playing_since = None;
        self.resume = false;
    }
    pub fn hold(&mut self, now: u64, held: bool) {
        if self.held == held {
            return;
        }
        self.held = held;
        if held {
            let was_playing = self.playing_since.is_some();
            self.pause(now);
            self.resume = was_playing;
        } else if self.resume {
            self.play(now);
        }
    }
    pub fn seek(&mut self, now: u64, pts: u64) -> u64 {
        self.generation += 1;
        self.pts = pts;
        if self.playing_since.is_some() {
            self.playing_since = Some(now);
        }
        self.generation
    }
    pub fn eligible(&self, now: u64, generation: u64, pts: u64) -> bool {
        generation == self.generation && pts <= self.position(now)
    }
}

use crate::store::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DECKS: usize = 4;
pub const MAX_FILES: usize = 1024;
pub const MAX_DURATION_US: i64 = 7 * 24 * 60 * 60 * 1_000_000;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub offset_ms: i32,
}
impl Item {
    pub fn title(&self) -> String {
        title(&self.path)
    }
}
fn title(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "untitled".into(), |f| f.to_string_lossy().into())
}
/// A saved playlist contains no instruction to resume playing on restart.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Playlist {
    pub items: Vec<Item>,
    pub selected: usize,
    pub position_us: i64,
    pub repeat: Repeat,
    pub level: u32,
    pub muted: bool,
    pub speed: u32,
    pub zoom: u32,
    pub pan: [i32; 2],
}
impl Default for Playlist {
    fn default() -> Self {
        Self {
            items: vec![],
            selected: 0,
            position_us: 0,
            repeat: Repeat::Off,
            level: 700,
            muted: false,
            speed: 1000,
            zoom: 100,
            pan: [0; 2],
        }
    }
}
impl Playlist {
    pub fn validate(&self) -> Result<()> {
        if self.items.len() > MAX_FILES
            || self.selected >= self.items.len().max(1)
            || !(0..=MAX_DURATION_US).contains(&self.position_us)
            || self.items.iter().any(|item| {
                !item.path.is_absolute() || !(-20_000..=20_000).contains(&item.offset_ms)
            })
            || self.level > 1000
            || !(500..=2000).contains(&self.speed)
            || !(50..=400).contains(&self.zoom)
            || self.pan.iter().any(|x| !(-100..=100).contains(x))
        {
            return Err(Error::Invalid("Invalid player state"));
        }
        Ok(())
    }
    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }
    pub fn offset_ms(&self) -> i32 {
        self.current().map_or(0, |v| v.offset_ms)
    }
    pub fn add(&mut self, paths: Vec<PathBuf>, replace: bool) -> Result<()> {
        let size = if replace { 0 } else { self.items.len() };
        if paths.is_empty()
            || size + paths.len() > MAX_FILES
            || paths.iter().any(|p| !p.is_absolute())
        {
            return Err(Error::Invalid("Choose up to 1024 local files"));
        }
        if replace {
            self.items.clear();
            self.selected = 0;
            self.position_us = 0
        }
        self.items
            .extend(paths.into_iter().map(|path| Item { path, offset_ms: 0 }));
        Ok(())
    }
    pub fn select(&mut self, index: usize) -> Result<()> {
        if index >= self.items.len() {
            return Err(Error::Invalid("Playlist changed"));
        }
        self.selected = index;
        self.position_us = 0;
        Ok(())
    }
    pub fn next(&self, natural: bool) -> Option<usize> {
        if self.items.is_empty() {
            None
        } else if natural && self.repeat == Repeat::One {
            Some(self.selected)
        } else if self.selected + 1 < self.items.len() {
            Some(self.selected + 1)
        } else if self.repeat == Repeat::All || !natural {
            Some(0)
        } else {
            None
        }
    }
    pub fn reorder(&mut self, from: usize, to: usize) -> Result<()> {
        if from >= self.items.len() || to >= self.items.len() {
            return Err(Error::Invalid("Playlist changed"));
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        if self.selected == from {
            self.selected = to
        } else if from < self.selected && self.selected <= to {
            self.selected -= 1
        } else if from > self.selected && self.selected >= to {
            self.selected += 1
        }
        Ok(())
    }
    pub fn remove(&mut self, index: usize) -> Result<bool> {
        if index >= self.items.len() {
            return Err(Error::Invalid("Playlist changed"));
        }
        self.items.remove(index);
        let changed = index == self.selected;
        if changed {
            self.position_us = 0;
            self.selected = index.min(self.items.len().saturating_sub(1));
        } else if index < self.selected {
            self.selected -= 1
        }
        Ok(changed)
    }
    pub fn shuffle(&mut self, seed: u64) {
        if self.items.len() < 2 {
            return;
        }
        self.items.swap(0, self.selected);
        self.selected = 0;
        let mut r = seed;
        for i in (2..self.items.len()).rev() {
            r = r.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = ((u128::from(r) * i as u128) >> 64) as usize + 1;
            self.items.swap(i, j)
        }
    }
    pub fn clear_others(&mut self) {
        if let Some(item) = self.current().cloned() {
            self.items = vec![item];
            self.selected = 0;
        }
    }
}
/// All time conversions use the original seek anchor, avoiding per-packet
/// rounding drift. Positive offset delays sound in real time at any rate.
#[derive(Clone, Copy, Debug)]
pub struct Timeline {
    pub anchor_us: i64,
    pub speed: u32,
    pub offset_ms: i32,
}
impl Timeline {
    pub fn new(list: &Playlist) -> Self {
        Self {
            anchor_us: list.position_us,
            speed: list.speed,
            offset_ms: list.offset_ms(),
        }
    }
    pub fn video(&self, elapsed_ns: u64) -> i64 {
        self.anchor_us.saturating_add(
            ((u128::from(elapsed_ns) * u128::from(self.speed)) / 1_000_000).min(i64::MAX as u128)
                as i64,
        )
    }
    /// Inverse of video(), rounded toward the first instant at which a
    /// source PTS is due. The audio offset belongs to the sample reader.
    pub fn elapsed(&self, pts_us: i64) -> u64 {
        (pts_us.saturating_sub(self.anchor_us).max(0) as u64)
            .saturating_mul(1_000_000)
            .div_ceil(u64::from(self.speed.max(1)))
    }
    pub fn sound(&self, elapsed_ns: u64) -> i64 {
        self.video(elapsed_ns)
            .saturating_sub(i64::from(self.offset_ms) * i64::from(self.speed))
    }
    pub fn frame(&self, n: u64, rate: u32) -> i64 {
        self.video(crate::audio::nanos(n, rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presentation_deadlines_round_to_the_first_valid_instant() {
        for speed in [500, 800, 951, 1000, 1250, 1999, 2000] {
            let t = Timeline {
                anchor_us: 820_001,
                speed,
                offset_ms: -120,
            };
            for pts in [820_002, 836_667, 940_921, MAX_DURATION_US] {
                let when = t.elapsed(pts);
                assert!(t.video(when) >= pts);
                assert!(t.video(when - 1) < pts);
            }
            assert_eq!(t.elapsed(10), 0);
        }
    }
    #[test]
    fn moving_duplicate_items_follows_the_current_one() {
        let path = std::env::temp_dir().join("same.mp4");
        let mut p = Playlist::default();
        p.add(vec![path; 5], false).unwrap();
        p.select(1).unwrap();
        p.items[1].offset_ms = -500;
        p.position_us = 4_000_000;
        p.reorder(4, 0).unwrap();
        assert_eq!(p.selected, 2);
        p.remove(0).unwrap();
        p.reorder(1, 3).unwrap();
        p.shuffle(123);
        assert_eq!(p.offset_ms(), -500);
        assert_eq!(p.position_us, 4_000_000);
        p.clear_others();
        assert_eq!(p.next(true), None);
        p.repeat = Repeat::One;
        assert_eq!(p.next(true), Some(0));
        assert!(p.remove(0).unwrap());
        assert_eq!(p.next(true), None)
    }
    #[test]
    fn offset_is_wall_time_even_after_seek_and_retiming() {
        for speed in [500, 1000, 1250, 2000] {
            let mut t = Timeline {
                anchor_us: 10_000_000,
                offset_ms: 200,
                speed,
            };
            assert_eq!(t.sound(200_000_000), 10_000_000);
            assert_eq!(t.sound(0), 10_000_000 - i64::from(speed) * 200);
            t.offset_ms = -20_000;
            assert_eq!(t.sound(0), 10_000_000 + i64::from(speed) * 20_000);
            assert_eq!(t.frame(44100 * 60 * 60, 44100), t.video(3_600_000_000_000));
        }
    }
}

mod tempo;
pub use tempo::Tempo;
