//! Local playback, scoped to the open conversation. Only source names enter
//! prompt variables. Absolute paths stay in the local player records.
use crate::output::{Gates, MUSIC, Output, VIDEO};
use h_call::{
    audio::SECOND,
    media::{DECKS, MAX_DURATION_US, Playlist, Repeat, Timeline},
    store::{Error, Id, Result, Store},
};
use h_stage::{
    Frame,
    decode::{self, Kind},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
mod actions;
pub use actions::{Displayed, Guard, INSPECT, Snapshot, TRANSPORT, entries};
mod deck;
mod worker;
use deck::Deck;

pub const LABELS: [&str; DECKS] = ["Video", "Listening", "Ambient 1", "Ambient 2"];

#[derive(Clone, Debug)]
pub enum Command {
    Load(Vec<PathBuf>, bool),
    Play,
    Pause,
    Stop,
    Seek(i64),
    Choose(usize),
    Next,
    Prev,
    Remove(usize),
    Reorder(usize, usize),
    Shuffle,
    Keep,
    Clear,
    Loop(Repeat),
    Speed(u32),
    Offset(i32),
    Mute(bool),
    Volume(u32),
    Zoom(u32),
    Pan([i32; 2]),
}
#[derive(Clone, Default)]
pub struct State {
    pub labels: Arc<[String]>,
    // Only filename offsets cross to the UI. The playlist can shorten
    // repeated folder prefixes without retaining the original paths.
    pub(crate) title_ranges: Arc<[std::ops::Range<usize>]>,
    pub index: usize,
    pub running: bool,
    pub waiting: bool,
    pub done: bool,
    pub position: i64,
    pub duration: Option<i64>,
    pub repeat: Repeat,
    pub volume: u32,
    pub muted: bool,
    pub peak: u32,
    pub speed: u32,
    pub offset: i32,
    pub error: Option<&'static str>,
}
// The controller polls independently of the display. A second upcoming
// frame spans a 60 Hz refresh plus decode, submit and controller jitter.
const LOOKAHEAD: usize = 2;
type Schedule = [Option<(u64, Frame)>; LOOKAHEAD];

#[derive(Clone, Default)]
pub struct View {
    schedule: Schedule,
    #[cfg(test)]
    pub silent_clock: Option<(Timeline, u64)>,
    pub decks: [State; DECKS],
    pub epoch: u64,
    pub picture: Option<Frame>,
    pub zoom: u32,
    pub pan: [i32; 2],
    pub active: bool,
    pub grant: Option<String>,
}
impl View {
    /// Paint only. Keep transport, capture authority and the model's clock
    /// at the actual presented position known by the controller.
    pub fn select_picture(&mut self, target_ns: u64) {
        for (due, picture) in self.schedule.iter().flatten() {
            if *due > target_ns {
                break;
            }
            self.picture = Some(picture.clone());
        }
    }
    pub fn release_lookahead(&mut self) {
        self.schedule = Default::default();
    }
    pub fn paint(&self, stage: &mut h_stage::Scene) {
        stage.video = self.picture.clone();
        stage.zoom = self.zoom as f32 / 100.;
        stage.offset = self.pan.map(|v| v as f32 / 100.);
    }
}
#[derive(Default)]
pub struct Player {
    actions: actions::Actions,
    call: Option<Id>,
    decks: [Deck; DECKS],
    dirty: bool,
    saved: u64,
    retry_at: Option<u64>,
}
impl Player {
    pub fn open(&mut self, db: &Store, call: Id) -> Result<()> {
        if self.call == Some(call) {
            return Ok(());
        }
        if self.save_pending() {
            return Err(Error::Invalid("Waiting to save the previous playlist"));
        }
        let mut decks = std::array::from_fn(|_| Deck::default());
        for (i, deck) in decks.iter_mut().enumerate() {
            deck.bus = VIDEO + i;
            deck.list = db.playlist(call, i)?;
            deck.names();
        }
        self.actions.clear();
        self.decks = decks;
        self.call = Some(call);
        self.dirty = false;
        Ok(())
    }
    pub fn leave(&mut self, db: &mut Store, controls: &Gates) -> Result<()> {
        if self.call.is_none() {
            return Ok(());
        }
        for deck in &mut self.decks {
            deck.cancel(controls, true)
        }
        self.actions.clear();
        if let Err(error) = self.save(db) {
            // The old decks are silent and detached from all actions.
            // Keep the data bound to their original call for a retry.
            self.retry_at = Some(0);
            return Err(error);
        }
        self.call = None;
        Ok(())
    }
    pub fn save_pending(&self) -> bool {
        self.retry_at.is_some()
    }
    fn save(&mut self, db: &mut Store) -> Result<()> {
        if let Some(call) = self.call {
            for (index, deck) in self.decks.iter().enumerate() {
                if deck.dirty {
                    db.save_playlist(call, index, &deck.list)?;
                }
            }
        }
        for deck in &mut self.decks {
            deck.dirty = false
        }
        self.dirty = false;
        self.retry_at = None;
        Ok(())
    }
    pub fn change(
        &mut self,
        call: Id,
        slot: usize,
        command: Command,
        output: &Output,
        now: u64,
    ) -> Result<()> {
        if Some(call) != self.call {
            return Err(Error::Invalid("The call changed"));
        }
        let deck = self
            .decks
            .get_mut(slot)
            .ok_or(Error::Invalid("Unknown media deck"))?;
        deck.command(command, &output.controls, now)?;
        self.actions.watch(self.decks[0].epoch);
        self.dirty = true;
        Ok(())
    }
    pub fn current(&self, call: Id, epoch: u64) -> bool {
        self.call == Some(call) && self.decks[0].epoch == epoch && self.decks[0].picture.is_some()
    }
    pub fn presentation(&self, output: &mut Output, paused: bool) -> View {
        let mut view = self.view(&output.controls);
        if !paused {
            view.schedule = self.decks[0].schedule(output);
        }
        view
    }
    pub fn view(&self, controls: &Gates) -> View {
        let video = &self.decks[0];
        View {
            schedule: Default::default(),
            decks: std::array::from_fn(|i| self.decks[i].state(controls)),
            epoch: video.epoch,
            #[cfg(test)]
            silent_clock: video.silent_clock,
            picture: video.picture.clone(),
            zoom: video.list.zoom,
            pan: video.list.pan,
            active: self.active(),
            grant: self.actions.label(),
        }
    }
    pub fn active(&self) -> bool {
        self.decks.iter().any(Deck::working) || self.actions.has_pending()
    }
    pub fn needs_device(&self) -> bool {
        self.decks.iter().any(Deck::audible)
    }
    /// Recreate only running, device-clocked readers. A silent video,
    /// a paused playlist and an already stopped slot keep their state.
    /// The epoch change also invalidates unconfirmed frame grants.
    pub fn reprime(&mut self, controls: &Gates, now: u64) {
        for deck in self.decks.iter_mut().filter(|d| d.audible()) {
            if deck.reprime(controls, now).is_err() {
                deck.fail(controls, "Cannot reopen this file. Press Play to retry.")
            }
        }
        self.actions.watch(self.decks[0].epoch);
    }
    pub fn lost(&mut self, controls: &Gates) {
        for deck in self.decks.iter_mut().filter(|v| v.audible()) {
            deck.fail(controls, "Output changed. Press Play to resume.")
        }
    }
    pub fn tick(
        &mut self,
        db: &mut Store,
        output: &mut Output,
        now: u64,
        paused: bool,
    ) -> Result<()> {
        for deck in self.decks.iter_mut().filter(|v| v.working()) {
            if let Err(e) = deck.tick(output, now, paused) {
                deck.fail(
                    &output.controls,
                    if let Error::Invalid(s) = e {
                        s
                    } else {
                        "Cannot play the selected file"
                    },
                );
                self.dirty = true;
            }
        }
        self.actions.watch(self.decks[0].epoch);
        let due = self.retry_at.map_or_else(
            || self.dirty || now.saturating_sub(self.saved) >= 5 * SECOND,
            |at| now >= at,
        );
        if due {
            self.saved = now;
            if let Err(error) = self.save(db) {
                self.retry_at = Some(now.saturating_add(SECOND));
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn context(&self, o: &mut h_call::prompt::Observations, paused: bool, fullscreen: bool) {
        let video = &self.decks[0];
        let listening = &self.decks[MUSIC - VIDEO];
        let ambient = &self.decks[MUSIC - VIDEO + 1..];
        let clock = format_time;
        let values = &mut o.values;
        // H's listening queue is independent of ambient tracks. Preserve
        // the tag names and expose local titles without the original paths.
        for (deck, name, list_name) in [
            (video, "video", "playlist"),
            (listening, "listening", "queue"),
        ] {
            let status = deck.status(paused);
            if status == "playing" {
                o.tags.insert(format!("{name}-playing"));
            }
            let list = &deck.list;
            let source = |index| {
                list.items
                    .get(index)
                    .map_or_else(|| "none".to_string(), h_call::media::Item::title)
            };
            for (key, value) in [
                ("status", status.to_owned()),
                ("source", source(list.selected)),
                ("upNext", source(list.selected + 1)),
                (
                    list_name,
                    if deck.labels.is_empty() {
                        "none".to_string()
                    } else {
                        deck.labels.join("\n")
                    },
                ),
                ("elapsed", clock(list.position_us)),
                (
                    "remaining",
                    deck.duration
                        .map_or_else(|| "unknown".to_string(), |t| clock(t - list.position_us)),
                ),
            ] {
                values.insert(format!("{name}.{key}"), value);
            }
        }
        let list = &video.list;
        values.insert(
            "video.fullscreen".into(),
            (fullscreen && !list.items.is_empty()).to_string(),
        );
        if ambient.iter().any(|d| d.status(paused) == "playing") {
            o.tags.insert("audio-playing".into());
        }
        let mut tracks = vec![];
        for (index, deck) in ambient.iter().enumerate() {
            let i = index + 1;
            if let Some(item) = deck.list.current() {
                let vol = match deck.list.level {
                    1000 => "full",
                    750.. => "med",
                    _ => "low",
                };
                let muted = if deck.list.muted { "muted" } else { vol };
                let looping = if deck.list.repeat == Repeat::Off {
                    ""
                } else {
                    " [looping]"
                };
                let remaining = deck
                    .duration
                    .map_or_else(|| "?".into(), |t| clock(t - deck.list.position_us));
                tracks.push(format!(
                    "{i}. {}, {muted}, {}, {}/{remaining}{looping}",
                    deck.status(paused),
                    item.title(),
                    clock(deck.list.position_us)
                ));
            }
        }
        for (key, value) in [
            (
                "video.loop",
                if list.repeat == Repeat::Off {
                    "off"
                } else {
                    "on"
                }
                .into(),
            ),
            ("audio.trackCount", tracks.len().to_string()),
            (
                "audio.tracks",
                if tracks.is_empty() {
                    "none".into()
                } else {
                    tracks.join("\n")
                },
            ),
        ] {
            values.insert(key.into(), value);
        }
    }
}
pub fn format_time(us: i64) -> String {
    let seconds = us.max(0) / 1_000_000;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests;
