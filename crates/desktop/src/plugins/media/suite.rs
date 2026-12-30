//! Official plugins are compiled with the desktop. Their private Rust
//! interface can evolve without widening the external executable protocol.
use super::*;
use crate::{plugins::official::Activations, tools::Entry};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Member {
    Audio,
    Video,
    Library,
}
use Member::*;
impl Member {
    pub const ALL: [Self; 3] = [Audio, Video, Library];
    pub fn id(self) -> &'static str {
        // Dots are outside the external package identifier alphabet.
        match self {
            Audio => "official.audio",
            Video => "official.video",
            Library => "official.library",
        }
    }
    pub(super) fn deck(slot: usize) -> Self {
        if slot == 0 { Video } else { Audio }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enabled {
    pub audio: bool,
    pub video: bool,
    pub library: bool,
}
impl Default for Enabled {
    fn default() -> Self {
        Self {
            audio: true,
            video: true,
            library: false,
        }
    }
}
impl Enabled {
    pub const OFF: Self = Self {
        audio: false,
        video: false,
        library: false,
    };
    pub const ALL: Self = Self {
        audio: true,
        video: true,
        library: true,
    };
    pub fn players(self) -> bool {
        self.audio || self.video
    }
    fn packages(self) -> impl Iterator<Item = &'static str> {
        Member::ALL
            .into_iter()
            .filter(move |&m| self.has(m))
            .map(Member::id)
    }
    pub fn slot(self, slot: usize) -> bool {
        slot < DECKS && self.has(Member::deck(slot))
    }
    pub fn has(self, m: Member) -> bool {
        match m {
            Audio => self.audio,
            Video => self.video,
            Library => self.library,
        }
    }
    pub fn with(mut self, m: Member, on: bool) -> Self {
        match m {
            Audio => self.audio = on,
            Video => self.video = on,
            Library => self.library = on,
        }
        self
    }
}
#[derive(Default)]
pub(super) struct Members {
    enabled: Enabled,
    owners: Activations,
}
impl Player {
    pub fn installed(db: &mut Store) -> Result<Self> {
        let mut player = Self::default();
        let mut enabled = match db.preference::<Enabled>("official_media") {
            Ok(config) => config.unwrap_or_default(),
            Err(Error::Invalid(_)) => {
                player.problem = Some("Cannot read Media settings. All media plugins are off.");
                Enabled::OFF
            }
            Err(error) => return Err(error),
        };
        if enabled.library {
            match library::Catalog::open(db) {
                Ok(catalog) => player.library = catalog,
                Err(Error::Invalid(_)) => {
                    player.problem = Some("Cannot read the saved index. Media Library is off.");
                    enabled.library = false;
                }
                Err(error) => return Err(error),
            }
        }
        player.members.enabled = enabled;
        player.members.owners = Activations::default().prepare(db, enabled.packages())?.0;
        Ok(player)
    }
    pub fn enabled(&self) -> Enabled {
        self.members.enabled
    }
    pub fn owns(&self, id: u64) -> bool {
        self.members.owners.owns(id)
    }
    pub fn owner(&self, m: Member) -> Option<u64> {
        self.members.owners.get(m.id())
    }
    pub fn sample_owners(&self, o: &mut h_call::prompt::Observations) {
        for (name, id) in &mut o.sampled {
            let m = match name.split('.').next() {
                Some("video") => Video,
                Some("audio" | "listening") => Audio,
                _ => continue,
            };
            if let Some(owner) = self.owner(m) {
                *id = owner
            }
        }
    }
    pub fn entries(&self) -> Vec<Entry> {
        let mut out = vec![];
        if let Some(id) = self.owner(Audio) {
            out.push(audio::controls(id));
        }
        if let Some(id) = self.owner(Video) {
            out.extend(video::entries(id));
        }
        if let Some(id) = self.owner(Library) {
            out.extend(self.library.entries(id, self.enabled()));
        }
        out
    }
    pub fn configure(&mut self, db: &mut Store, gates: &Gates, next: Enabled) -> Result<Vec<u64>> {
        let old = self.enabled();
        if old == next {
            return Ok(vec![]);
        }
        // Prepare fallible loads before changing any live registration.
        let (owners, retired) = self.members.owners.prepare(db, next.packages())?;
        let library = if next.library && !old.library {
            Some(library::Catalog::open(db)?)
        } else {
            None
        };
        let mut restored = vec![];
        if let Some(call) = self.call {
            for slot in 0..DECKS {
                if next.slot(slot) && !old.slot(slot) {
                    restored.push((slot, db.playlist(call, slot)?));
                }
            }
        }
        if old.library && !next.library {
            self.library.save(db)?;
        }
        db.prefer("official_media", &next)?;
        self.actions.retire(&retired);
        for (slot, d) in self.decks.iter_mut().enumerate() {
            if old.slot(slot) && !next.slot(slot) && self.call.is_some() {
                d.cancel(gates, true);
            }
        }
        if !next.video {
            self.actions.grant = None;
            self.actions.displayed.update(0, None);
        }
        for (slot, list) in restored {
            let d = &mut self.decks[slot];
            if !d.dirty {
                d.list = list;
            }
            d.names();
        }
        if let Some(library) = library {
            self.library = library
        }
        if !next.library {
            self.library = Default::default();
        }
        self.problem = None;
        self.members = Members {
            enabled: next,
            owners,
        };
        Ok(retired)
    }
}
