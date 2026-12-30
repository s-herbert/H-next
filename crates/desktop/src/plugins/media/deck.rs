use super::*;
use worker::{Chunk, Task};

#[derive(Default)]
pub(super) struct Deck {
    pub bus: usize,
    pub list: Playlist,
    pub dirty: bool,
    pub epoch: u64,
    pub picture: Option<Frame>,
    pub labels: Arc<[String]>,
    title_ranges: Arc<[std::ops::Range<usize>]>,
    pub duration: Option<i64>,
    running: bool,
    done: bool,
    error: Option<&'static str>,
    waiting: bool,
    updated: u64,
    video: Option<Task>,
    next: std::collections::VecDeque<(Frame, i64)>,
    picture_end: i64,
    has_audio: bool,
    sound: Option<Task>,
    block: Vec<[f32; 2]>,
    cursor: usize,
    sent: u64,
    drained: bool,
    started: bool,
    audio_clock: Option<Timeline>,
    pub(super) silent_clock: Option<(Timeline, u64)>,
}
impl Deck {
    pub fn names(&mut self) {
        self.labels = self.list.items.iter().map(|item| item.title()).collect();
        if self.bus == MUSIC {
            self.title_ranges = self
                .list
                .items
                .iter()
                .zip(self.labels.iter())
                .map(|(item, name)| listening_title(&item.path, name))
                .collect();
        }
    }
    pub fn working(&self) -> bool {
        self.running || self.video.is_some()
    }
    pub fn audible(&self) -> bool {
        self.running && self.has_audio && !self.drained
    }
    pub fn state(&self, controls: &Gates) -> State {
        State {
            labels: self.labels.clone(),
            title_ranges: self.title_ranges.clone(),
            index: self.list.selected,
            running: self.running,
            waiting: self.waiting,
            done: self.done,
            position: self.list.position_us,
            duration: self.duration,
            repeat: self.list.repeat,
            volume: self.list.level,
            muted: self.list.muted,
            peak: controls.peak(self.bus),
            speed: self.list.speed,
            offset: self.list.offset_ms(),
            error: self.error,
        }
    }
    pub fn status(&self, paused: bool) -> &'static str {
        if self.list.items.is_empty() {
            "none"
        } else if self.done {
            "completed, nothing currently playing"
        } else if self.error.is_some() {
            "stopped"
        } else if self.running && !paused {
            if self.waiting { "buffering" } else { "playing" }
        } else {
            "paused"
        }
    }
    pub fn cancel(&mut self, controls: &Gates, clear: bool) {
        let id = controls.cut(self.bus);
        controls.hold(self.bus, true);
        self.video = None;
        self.next.clear();
        self.sound = None;
        self.block.clear();
        self.cursor = 0;
        self.sent = 0;
        self.drained = false;
        self.started = false;
        self.silent_clock = None;
        self.audio_clock = None;
        self.running = false;
        self.has_audio = false;
        self.waiting = false;
        if clear {
            self.picture = None;
            self.picture_end = 0;
            self.epoch = id;
        }
    }
    pub fn fail(&mut self, controls: &Gates, error: &'static str) {
        self.cancel(controls, false);
        self.error = Some(error);
    }
    fn start(&mut self, controls: &Gates, now: u64, play: bool) -> Result<()> {
        self.cancel(controls, true);
        self.error = None;
        self.done = false;
        let item = self
            .list
            .current()
            .ok_or(Error::Invalid("Open a local file first"))?;
        crate::files::check_local(&item.path)?;
        let clock = Timeline::new(&self.list);
        if self.bus == VIDEO {
            self.video = Some(Task::new(item.path.clone(), Kind::Video, clock, 48_000));
        } else {
            self.has_audio = true;
        }
        controls.volume(self.bus, if self.list.muted { 0 } else { self.list.level });
        self.updated = now;
        self.running = play;
        self.waiting = self.working();
        self.audio_clock = Some(clock);
        Ok(())
    }
    pub fn reprime(&mut self, controls: &Gates, now: u64) -> Result<()> {
        debug_assert!(self.audible());
        self.command(Command::Seek(self.list.position_us), controls, now)?;
        // Same item and position. Don't drop the device request and
        // reset the recovery budget while video metadata is re-read.
        self.has_audio = true;
        Ok(())
    }
    pub fn command(&mut self, cmd: Command, controls: &Gates, now: u64) -> Result<()> {
        use Command::*;
        let playing = self.running;
        self.dirty = true;
        match cmd {
            Load(paths, replace) => {
                for path in &paths {
                    crate::files::check_local(path)?;
                    let kind = decode::supported(path)
                        .ok_or(Error::Invalid("Unsupported file extension"))?;
                    if self.bus == VIDEO && kind != Kind::Video {
                        return Err(Error::Invalid("Choose a video for this deck"));
                    }
                }
                let begin = replace || self.list.items.is_empty();
                self.list.add(paths, replace)?;
                self.names();
                if begin {
                    self.duration = None;
                    self.start(controls, now, true)?
                }
            }
            Clear => {
                self.cancel(controls, true);
                self.list.items.clear();
                self.names();
                self.list.selected = 0;
                self.list.position_us = 0;
                self.duration = None;
                self.done = false;
                self.error = None;
            }
            Remove(index) => {
                let replace = self.list.remove(index)?;
                self.names();
                if replace {
                    self.duration = None;
                    self.error = None;
                    self.done = false;
                    if self.list.items.is_empty() {
                        self.cancel(controls, true)
                    } else {
                        self.start(controls, now, playing)?
                    }
                }
            }
            Reorder(from, to) => {
                self.list.reorder(from, to)?;
                self.names()
            }
            Shuffle => {
                self.list.shuffle(now);
                self.names()
            }
            Keep => {
                self.list.clear_others();
                self.names()
            }
            Choose(i) => {
                self.list.select(i)?;
                self.duration = None;
                self.start(controls, now, true)?
            }
            Next => {
                return self.command(
                    Choose(
                        self.list
                            .next(false)
                            .ok_or(Error::Invalid("Empty playlist"))?,
                    ),
                    controls,
                    now,
                );
            }
            Prev => {
                return self.command(
                    Choose(
                        self.list
                            .selected
                            .checked_sub(1)
                            .unwrap_or_else(|| self.list.items.len().saturating_sub(1)),
                    ),
                    controls,
                    now,
                );
            }
            Play if !playing => {
                if self.done {
                    self.list.position_us = 0
                }
                self.start(controls, now, true)?;
            }
            Pause if playing => self.cancel(controls, false),
            Play | Pause => {}
            Stop => {
                self.cancel(controls, true);
                self.list.position_us = 0;
                self.done = false;
                self.error = None;
            }
            Seek(at) => {
                self.list.position_us = at.clamp(
                    0,
                    self.duration
                        .unwrap_or(MAX_DURATION_US)
                        .saturating_sub(1)
                        .max(0),
                );
                self.start(controls, now, playing)?;
            }
            Loop(mode) => self.list.repeat = mode,
            Mute(on) => {
                self.list.muted = on;
                controls.volume(self.bus, if on { 0 } else { self.list.level });
            }
            Volume(v) => {
                self.list.level = v.min(1000);
                if !self.list.muted {
                    controls.volume(self.bus, self.list.level);
                }
            }
            Offset(v) => {
                if self.bus != VIDEO {
                    return Err(Error::Invalid("Only video has a sound offset"));
                }
                let index = self.list.selected;
                self.list
                    .items
                    .get_mut(index)
                    .ok_or(Error::Invalid("Open a video first"))?
                    .offset_ms = v.clamp(-20_000, 20_000);
                if playing {
                    self.start(controls, now, true)?
                }
            }
            Speed(v) => {
                self.list.speed = v.clamp(500, 2000);
                if playing {
                    self.start(controls, now, true)?
                }
            }
            Zoom(v) => self.list.zoom = v.clamp(50, 400),
            Pan(v) => self.list.pan = v.map(|v| v.clamp(-100, 100)),
        }
        Ok(())
    }
    fn pictures(&mut self, at: i64) -> Result<bool> {
        if self.bus != VIDEO {
            return Ok(true);
        }
        for _ in 0..12 {
            if self.next.front().is_some_and(|(v, _)| v.pts_us <= at) {
                let (v, d) = self.next.pop_front().unwrap();
                self.picture_end = v.pts_us.saturating_add(d);
                self.picture = Some(v);
                continue;
            }
            if self.next.len() >= LOOKAHEAD {
                break;
            }
            let Some(task) = self.video.as_mut() else {
                break;
            };
            match task.poll()? {
                Some(Chunk::Info(info)) => {
                    self.has_audio = info.audio;
                    self.duration = info.duration_us;
                }
                Some(Chunk::Image(v, d)) => self.next.push_back((v, d)),
                Some(Chunk::End) => {
                    self.video = None;
                    if self.picture.is_none() && self.next.is_empty() {
                        return Err(Error::Invalid("No frames at this position"));
                    }
                    let end = self
                        .next
                        .back()
                        .map_or(self.picture_end, |(v, d)| v.pts_us.saturating_add(*d));
                    self.duration = Some(end.max(1));
                    break;
                }
                Some(Chunk::Sound(_)) => {
                    return Err(Error::Invalid("Unexpected audio on picture reader"));
                }
                None => break,
            }
        }
        Ok(!self.next.is_empty() || self.video.is_none() || self.picture_end > at)
    }
    pub(super) fn schedule(&self, output: &mut Output) -> Schedule {
        if !self.running || self.waiting || self.bus != VIDEO {
            return Default::default();
        }
        std::array::from_fn(|i| {
            let (v, _) = self.next.get(i)?;
            let due = if self.audible() {
                let ns = self.audio_clock?.elapsed(v.pts_us);
                let device = output.device.as_mut()?;
                let n = (u128::from(ns) * u128::from(device.rate)).div_ceil(u128::from(SECOND));
                let port = device.port(VIDEO);
                if port.epoch() != self.epoch {
                    return None;
                }
                port.deadline(n as u64)?
            } else {
                let (clock, start) = self.silent_clock?;
                start.saturating_add(clock.elapsed(v.pts_us))
            };
            Some((due, v.clone()))
        })
    }
    fn pump(&mut self, dev: &mut crate::output::Device) -> Result<bool> {
        let clock = self
            .audio_clock
            .ok_or(Error::Invalid("Missing audio anchor"))?;
        let rate = dev.rate;
        if self.sound.is_none() && self.sent == 0 {
            let path = self
                .list
                .current()
                .ok_or(Error::Invalid("Missing media"))?
                .path
                .clone();
            self.sound = Some(Task::new(path, Kind::Audio, clock, rate));
        }
        let port = dev.port(self.bus);
        // Do not let one fast reader fill a whole tick. The SPSC ring caps
        // total lookahead. Only presented frames advance the media clock.
        let mut work = port.space().min((rate / 25) as usize);
        while work > 0 {
            if self.cursor == self.block.len() {
                let Some(task) = &mut self.sound else { break };
                match task.poll()? {
                    Some(Chunk::Info(info)) => {
                        if self.bus != VIDEO {
                            self.duration = info.duration_us
                        }
                        continue;
                    }
                    Some(Chunk::Sound(chunk)) => {
                        self.block = chunk;
                        self.cursor = 0;
                    }
                    Some(Chunk::End) => {
                        self.sound = None;
                        break;
                    }
                    Some(Chunk::Image(..)) => {
                        return Err(Error::Invalid("Unexpected picture on audio reader"));
                    }
                    None => break,
                }
            }
            let n = work.min(self.block.len() - self.cursor);
            for sample in &self.block[self.cursor..self.cursor + n] {
                if !port.send(*sample, self.sent + 1) {
                    return Err(Error::Invalid("Media buffer full"));
                }
                self.sent += 1;
            }
            self.cursor += n;
            work -= n;
        }
        let played = port.position();
        self.started |=
            self.sent.saturating_sub(played) >= u64::from(rate) / 40 || self.sound.is_none();
        if played >= self.sent && self.sound.is_none() {
            self.drained = true;
            if self.sent == 0 && self.bus != VIDEO {
                return Err(Error::Invalid("No playable samples at this position"));
            }
        }
        self.list.position_us = clock.frame(played, rate);
        Ok(self.started && (self.drained || played < self.sent))
    }
    pub fn tick(&mut self, output: &mut Output, now: u64, paused: bool) -> Result<()> {
        let gates = &output.controls;
        let last = self.list.position_us;
        let mut ready = self.pictures(last)?;
        if !self.running {
            if ready {
                self.cancel(gates, false)
            }
            return Ok(());
        }
        if paused {
            self.silent_clock = None;
            self.updated = now;
            return Ok(());
        }
        if self.audible() {
            let Some(device) = &mut output.device else {
                return Ok(());
            };
            ready &= self.pump(device)?;
            if self.sound.is_none() {
                gates.queued_media(self.bus, self.epoch);
            }
            ready &= self.pictures(self.list.position_us)?;
            gates.hold(self.bus, !ready);
        }
        if ready && !self.audible() && self.bus == VIDEO {
            let (clock, origin) = *self
                .silent_clock
                .get_or_insert((Timeline::new(&self.list), now));
            let at = clock.video(now.saturating_sub(origin));
            if self.pictures(at)? {
                self.list.position_us = at
            } else {
                ready = false
            }
        }
        if !ready {
            self.silent_clock = None;
            if now.saturating_sub(self.updated) > 10 * SECOND {
                return Err(Error::Invalid("Player stalled. Press Play to retry."));
            }
        } else {
            self.updated = now
        }
        self.waiting = !ready;
        self.dirty |= self.list.position_us != last;
        let ended = if self.bus == VIDEO {
            self.video.is_none()
                && self.next.is_empty()
                && self.picture.is_some()
                && self.list.position_us >= self.picture_end
        } else {
            self.drained
        };
        if ended {
            if let Some(i) = self.list.next(true) {
                self.command(Command::Choose(i), gates, now)?;
            } else {
                self.cancel(gates, false);
                self.done = true;
                self.list.position_us = self.duration.unwrap_or(self.list.position_us);
                self.dirty = true;
            }
        }
        Ok(())
    }
}

// Match H's listeningDisplayName. Only strip exact, lowercase kebab-case
// prefixes. Prompt variables and the Player drawer keep the real filename.
fn listening_title(path: &Path, name: &str) -> std::ops::Range<usize> {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    fn kebab(s: &str) -> bool {
        s.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
    }
    fn trim<'s>(s: &'s str, folder: &Path) -> Option<&'s str> {
        let prefix = folder.file_name()?.to_str()?;
        kebab(prefix).then_some(())?;
        s.strip_prefix(prefix)?.strip_prefix('-')
    }
    let Some(dir) = path.parent().filter(|_| kebab(stem)) else {
        return 0..stem.len();
    };
    let tail = dir
        .parent()
        .and_then(|parent| trim(stem, parent))
        .and_then(|s| trim(s, dir))
        .or_else(|| trim(stem, dir))
        .unwrap_or(stem);
    stem.len() - tail.len()..stem.len()
}

#[test]
fn playlist_abbreviates_only_matching_folder_names() {
    for (name, title) in [
        ("second-file.mp3", "file"),
        ("first-second-long-file.mp3", "long-file"),
        ("another-file.mp3", "another-file"),
        ("Second-file.mp3", "Second-file"),
        ("second_file.mp3", "second_file"),
        ("second-rêve.mp3", "second-rêve"),
        ("second--file.mp3", "second--file"),
    ] {
        let path = Path::new("first").join("second").join(name);
        assert_eq!(&name[listening_title(&path, name)], title);
    }
}
