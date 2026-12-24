//! Exact utterance identity owns loading, caching and output. There are at
//! most two network jobs and two stretch workers on one device speech bus.
use crate::timing::Event as Timing;
use crate::{
    eleven::{self, Settings},
    output::{Output, Port, VOICE},
    provider::Providers,
    secrets::{ELEVEN, Keys},
};
use h_call::{
    audio::SECOND,
    captions::{Mapped, Pronunciation},
    lane::Failure,
    playback::{Piece, Playback, Recording, ReplayMode, Synthesis},
    speech::RATE,
    store::{Error, Result, Store},
    stretch::{Color, Sample, Stretch},
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};
const BUDGET: usize = 256 * 1024 * 1024;
const START: usize = RATE as usize * 2 * 60 / 1000;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize, Debug)]
#[serde(default)]
pub struct Mix {
    pub tempo: u32,
    pub pitch: u32,
    pub gain: u32,
    pub master: u32,
    pub color: Color,
}
impl Default for Mix {
    fn default() -> Self {
        Self {
            tempo: 1000,
            pitch: 1000,
            gain: 850,
            master: 1000,
            color: Color::default(),
        }
    }
}
impl Mix {
    fn rate(self) -> u64 {
        (self.tempo as u64) << 32 | self.pitch as u64
    }
}
struct Pump {
    // Absolute through-frames within one device lease. Alignment and
    // cache records stay local to the individual synthesis request.
    base: u64,
    tx: mpsc::SyncSender<(Vec<u8>, bool)>,
    rx: mpsc::Receiver<Vec<Sample>>,
    sent: usize,
    converted: u64,
    pending: Option<(Vec<u8>, bool)>,
    ended: bool,
    rate: Arc<AtomicU64>,
    head: std::vec::IntoIter<Sample>,
    silence: usize,
    hz: u32,
}
impl Pump {
    fn new(hz: u32, mix: Mix, break_ms: u32) -> Result<Self> {
        let (tx, input) = mpsc::sync_channel::<(Vec<u8>, bool)>(2);
        let (output, rx) = mpsc::sync_channel(2);
        let rate = Arc::new(AtomicU64::new(mix.rate()));
        let controls = rate.clone();
        std::thread::Builder::new()
            .name("voice-stretch".into())
            .spawn(move || {
                let mut s = Stretch::new(hz, mix.color);
                while let Ok((samples, done)) = input.recv() {
                    s.feed(&samples);
                    loop {
                        let setting = controls.load(Ordering::Acquire);
                        let Some(buf) = s.render(done, (setting >> 32) as u32, setting as u32)
                        else {
                            break;
                        };
                        if output.send(buf).is_err() {
                            return;
                        }
                    }
                    if done {
                        return;
                    }
                }
            })?;
        Ok(Self {
            base: 0,
            tx,
            rx,
            rate,
            sent: 0,
            converted: 0,
            pending: None,
            ended: false,
            head: Default::default(),
            silence: hz as usize * break_ms as usize / 1000,
            hz,
        })
    }
    fn fill(
        &mut self,
        port: &mut Port,
        mix: Mix,
        r: &Recording,
        done: bool,
        timed_through: u64,
    ) -> Result<()> {
        self.rate.store(mix.rate(), Ordering::Release);
        let bytes = r.pcm.len() & !1;
        while !self.ended && (bytes > self.sent || done) {
            // Backpressure can last for many controller ticks. Retain the
            // unsent slice instead of allocating and copying it each time.
            let block = self.pending.take().unwrap_or_else(|| {
                let next = bytes.min(self.sent + RATE as usize / 4);
                (r.pcm[self.sent..next].to_vec(), next == bytes && done)
            });
            let next = self.sent + block.0.len();
            let end = block.1;
            match self.tx.try_send(block) {
                Ok(()) => {
                    self.sent = next;
                    self.ended = end
                }
                Err(mpsc::TrySendError::Full(pending)) => {
                    self.pending = Some(pending);
                    break;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(Error::Invalid("Speech preparation stopped"));
                }
            }
        }
        // Keep ~96ms in the quarter-second ring for responsive live changes.
        let available = port.space().saturating_sub(self.hz as usize * 154 / 1000);
        for _ in 0..available {
            if self.silence > 0 {
                if port.send([0.; 2], self.base) {
                    self.silence -= 1;
                }
                continue;
            }
            if self.head.len() == 0 {
                match self.rx.try_recv() {
                    Ok(next) => {
                        port.begin_span();
                        self.head = next.into_iter()
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected)
                        if self.ended && self.converted == r.frames() =>
                    {
                        break;
                    }
                    Err(_) => return Err(Error::Invalid("Speech conversion failed")),
                }
            }
            // The stretch worker can already have converted samples for
            // a word whose timestamps haven't arrived yet. Keep that
            // exact suffix here until the controller can cue it.
            if timed_through == 0
                || self
                    .head
                    .as_slice()
                    .first()
                    .is_some_and(|f| f.through > timed_through)
            {
                break;
            }
            if let Some(f) = self.head.next() {
                if !port.send(f.pcm, self.base + f.through) {
                    return Err(Error::Invalid("Audio buffer overrun"));
                }
                self.converted = f.through;
            }
        }
        Ok(())
    }
}

struct Load {
    cached: bool,
    piece: Piece,
    map: Mapped,
    key: Synthesis,
    record: Recording,
    job: Option<eleven::Job>,
    dirty: bool,
    problem: Option<&'static str>,
}
impl Load {
    fn poll(&mut self, db: &mut Store, cache: bool, warning: &mut Option<String>) -> Result<()> {
        use tokio::sync::mpsc::error::TryRecvError;
        let Some(task) = &mut self.job else {
            return Ok(());
        };
        for _ in 0..4 {
            match task.rx.try_recv() {
                Ok(eleven::Event::Data(mut chunk)) => {
                    self.record.pcm.append(&mut chunk.pcm);
                    if let Some(labels) = chunk.alignment {
                        self.record.alignment.push(labels);
                        self.dirty = true;
                    }
                }
                Ok(eleven::Event::End(Ok(()))) => {
                    self.record.validate()?;
                    self.job = None;
                    self.dirty = true;
                    if cache
                        && !matches!(db.cache_speech(&self.key, &self.record, BUDGET), Ok(true))
                    {
                        // Failure to retain valid audio isn't failure to
                        // deliver it. No retry or extra paid synthesis.
                        *warning =
                            Some("Could not save speech. Replay may require synthesis.".into());
                    }
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Ok(eleven::Event::End(Err(e))) => return Err(Error::Invalid(e)),
                Err(TryRecvError::Disconnected) => {
                    return Err(Error::Invalid("Speech worker disconnected"));
                }
            }
        }
        Ok(())
    }
}

/// Debounce rapid browsing. The worker has a read-only path, applied
/// synthesis options and a cancellation flag. No API key or writer lock.
pub struct CacheProbe {
    cancel: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
    rx: tokio::sync::oneshot::Receiver<bool>,
}
impl CacheProbe {
    pub fn poll(&mut self) -> Option<bool> {
        match self.rx.try_recv() {
            Ok(hit) => Some(hit),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => None,
            Err(_) => Some(false),
        }
    }
}
impl Drop for CacheProbe {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Voice {
    pub settings: Settings,
    warning: Option<String>,
    pub mix: Mix,
    aliases: Pronunciation,
    active: Option<Load>,
    next: Option<Load>,
    // A repeated request has its own caption mapping and position, but
    // takes ownership of the first recording after the last frame plays.
    repeat: Option<(Piece, Mapped)>,
    prefetch_error: Option<(Piece, Error)>,
    pump: Option<Pump>,
    joined: Option<(Piece, Pump)>,
    epoch: u64,
    previous: Option<(Piece, String)>,
    #[cfg(test)]
    pub test_route: Option<String>,
}
impl Voice {
    pub fn probe(&self, db: &Store, p: &Providers, id: h_call::store::Id) -> Option<CacheProbe> {
        if !self.settings.cache || self.settings.voice.is_empty() {
            return None;
        }
        let reader = db.reader().ok()?;
        let settings = self.settings.clone();
        let aliases = self.aliases.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = cancel.clone();
        let task = p.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            let result = tokio::task::spawn_blocking(move || {
                reader
                    .replay_cached(id, flag, |spoken, prior| {
                        settings.synthesis(&aliases.apply(spoken).spoken, prior)
                    })
                    .unwrap_or(false)
            })
            .await;
            let _ = tx.send(result.unwrap_or(false));
        });
        Some(CacheProbe { cancel, task, rx })
    }
    pub fn apply(&mut self, p: &mut Playback, settings: Settings) -> Result<()> {
        let aliases = settings.validate()?;
        p.configure(settings.enabled && settings.autoplay, settings.enabled)?;
        self.settings = settings;
        self.aliases = aliases;
        Ok(())
    }
    fn load(
        &self,
        piece: Piece,
        map: Mapped,
        key: Synthesis,
        mode: ReplayMode,
        services: &Services<'_>,
    ) -> Result<Load> {
        if self.settings.cache
            && let Some(record) = services.db.cached_speech(&key)?
        {
            return Ok(Load {
                cached: true,
                map,
                record,
                key,
                piece,
                job: None,
                dirty: true,
                problem: None,
            });
        }
        if mode == ReplayMode::CacheOnly || !self.settings.enabled {
            return Err(Error::Invalid(
                "Cached audio is no longer available. Use Play voice to allow synthesis.",
            ));
        }
        let token = services
            .keys
            .get(ELEVEN)?
            .ok_or(Error::Invalid("Set an ElevenLabs key in Voice"))?;
        let p = services.providers;
        #[cfg(test)]
        let job = eleven::start_at(
            &p.runtime,
            &p.client,
            &key,
            token,
            self.settings.streaming,
            self.test_route
                .as_deref()
                .ok_or(Error::Invalid("Tests cannot contact ElevenLabs"))?,
        )?;
        #[cfg(not(test))]
        let job = eleven::start(&p.runtime, &p.client, &key, token, self.settings.streaming)?;
        Ok(Load {
            cached: false,
            map,
            record: Recording {
                pcm: vec![],
                alignment: vec![],
            },
            key,
            piece,
            job: Some(job),
            dirty: true,
            problem: None,
        })
    }
    pub fn interrupt(&mut self, output: &Output, playback: &mut Playback) {
        if let Some(active) = &self.active {
            playback.note_speech_cut(active.piece, output.speech_cut(self.epoch));
        }
        self.cancel(output)
    }
    pub fn cancel(&mut self, output: &Output) {
        output.controls.end_tail();
        self.reset(output);
    }
    fn reset(&mut self, output: &Output) {
        if self.active.is_some() || self.pump.is_some() {
            output.controls.cut(VOICE);
        }
        self.active = None;
        self.next = None;
        self.repeat = None;
        self.prefetch_error = None;
        self.pump = None;
        self.joined = None;
        self.previous = None;
    }
    pub(crate) fn base(&self) -> u64 {
        self.pump.as_ref().map_or(0, |pump| pump.base)
    }
    fn advance(&mut self, now: u64, p: &mut Playback, s: &mut Services<'_>) -> Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|x| p.piece() != Some(x.piece))
        {
            let old = self.active.take().unwrap();
            if let Some((piece, pump)) = self
                .joined
                .take()
                .filter(|(piece, _)| p.piece() == Some(*piece))
            {
                let mut next =
                    if let Some((_, map)) = self.repeat.take().filter(|(id, _)| *id == piece) {
                        Load {
                            piece,
                            map,
                            cached: true,
                            dirty: true,
                            ..old
                        }
                    } else {
                        self.next
                            .take()
                            .filter(|x| x.piece == piece)
                            .ok_or(Error::Invalid("Missing speech continuation"))?
                    };
                s.output.controls.timing.record(Timing::Voice {
                    epoch: self.epoch,
                    cached: next.cached,
                });
                // Playback transferred this recording's validated cues at
                // the exact boundary. Do not align the new piece a second time.
                next.dirty = false;
                s.output.controls.timing.record(Timing::Sealed {
                    epoch: self.epoch,
                    from: pump.base,
                    frames: next.record.frames(),
                });
                self.active = Some(next);
                self.previous = None;
                self.pump = Some(pump);
            } else {
                s.output.controls.cut(VOICE);
                self.pump = None;
                if let Some((piece, map)) = self.repeat.take()
                    && p.piece() == Some(piece)
                    && old.job.is_none()
                    && old.problem.is_none()
                {
                    self.previous = None;
                    self.next = Some(Load {
                        piece,
                        map,
                        cached: true,
                        dirty: true,
                        ..old
                    });
                } else {
                    self.previous = Some((old.piece, old.key.transformed));
                }
            }
        }
        if p.piece().is_none() {
            if !p.provisional() {
                self.reset(s.output);
            }
            return Ok(());
        }
        if p.paused() {
            // Complete already authorized requests under backpressure even
            // during a long hold. Never start new work or advance playback.
            for item in [&mut self.active, &mut self.next].into_iter().flatten() {
                if item.problem.is_none()
                    && let Err(err) = item.poll(s.db, self.settings.cache, &mut self.warning)
                {
                    item.problem = Some(match err {
                        Error::Invalid(msg) => msg,
                        _ => "Speech loading failed",
                    });
                    item.job = None;
                }
            }
        }
        if self.active.is_none() && self.settings.cache {
            p.reuse_cached_replay(s.db, |text| {
                self.settings
                    .synthesis(&self.aliases.apply(text).spoken, None)
            })?;
        }
        let Some((piece, text)) = p.voice_job(0) else {
            return Ok(());
        };
        if self.active.is_none() {
            self.epoch = s.output.controls.cut(VOICE);
            if let Some((_, e)) = self.prefetch_error.take().filter(|(id, _)| *id == piece) {
                return Err(e);
            }
            let prev = self
                .previous
                .as_ref()
                .filter(|(x, _)| {
                    p.contiguous(piece) && x.clip == piece.clip && x.index + 1 == piece.index
                })
                .map(|(_, txt)| txt.as_str());
            let next = if let Some(prefetch) = self.next.take().filter(|next| next.piece == piece) {
                prefetch
            } else {
                let map = self.aliases.apply(text);
                let key = self.settings.synthesis(&map.spoken, prev);
                self.load(piece, map, key, p.replay_mode(piece.clip), s)?
            };
            s.output.controls.timing.record(Timing::Voice {
                epoch: self.epoch,
                cached: next.cached,
            });
            self.active = Some(next);
        }
        if self.epoch != s.output.controls.epoch(VOICE) {
            return Ok(());
        }
        let load = self.active.as_mut().unwrap();
        if let Some(e) = load.problem {
            return Err(Error::Invalid(e));
        }
        load.poll(s.db, self.settings.cache, &mut self.warning)?;
        let sealed = load.job.is_none();
        let frames = load.record.frames();
        if load.dirty && frames > 0 {
            let cues = load.map.align(&load.record.alignment, frames, sealed);
            if !p.extend(piece, frames, cues, sealed)? {
                return Ok(());
            }
            if sealed {
                s.output.controls.timing.record(Timing::Sealed {
                    epoch: self.epoch,
                    from: self.pump.as_ref().map_or(0, |pump| pump.base),
                    frames,
                })
            }
            load.dirty = false;
        } else if !sealed && !p.more_samples(piece, frames)? {
            return Ok(());
        }
        if let Some(dev) = s.output.device.as_mut()
            && (sealed || load.record.pcm.len() >= START)
        {
            let rate = dev.rate;
            let port = dev.port(VOICE);
            if port.epoch() != self.epoch {
                return Ok(());
            }
            if self.pump.is_none() {
                s.output.controls.expect_voice(self.epoch);
                self.pump = Some(Pump::new(
                    rate,
                    self.mix,
                    if !p.paragraph_break(piece) {
                        0
                    } else {
                        self.settings.break_ms
                    },
                )?);
            }
            if (cfg!(test) || s.output.controls.timing.active()) && p.timed_through(piece) > 0 {
                s.output.controls.mark_ready(self.epoch, now);
            }
            let pump = self.pump.as_mut().unwrap();
            pump.fill(port, self.mix, &load.record, sealed, p.timed_through(piece))?;
            if pump.ended && pump.converted == frames {
                // Only a sealed, prepared recording in this same speech
                // step can share the ring. An action or clip change always
                // ends this lease. Identical inputs reuse the active PCM.
                let successor = self
                    .next
                    .as_ref()
                    .filter(|n| n.job.is_none() && n.problem.is_none())
                    .map(|n| (n.piece, &n.record, &n.map))
                    .or_else(|| {
                        self.repeat
                            .as_ref()
                            .map(|(piece, map)| (*piece, &load.record, map))
                    })
                    .filter(|(n, _, _)| {
                        n.clip == piece.clip && n.index == piece.index + 1 && p.contiguous(*n)
                    });
                if let Some((upcoming, record, map)) = successor
                    && self.prefetch_error.is_none()
                {
                    if self.joined.is_none() {
                        let gap = if p.paragraph_break(upcoming) {
                            self.settings.break_ms
                        } else {
                            0
                        };
                        let mut prepare = || -> Result<_> {
                            let prepared = Pump::new(rate, self.mix, gap)?;
                            let labels = map.align(&record.alignment, record.frames(), true);
                            if !p.join_recording(upcoming, record.frames(), labels)? {
                                return Err(Error::Invalid("Speech continuation changed"));
                            }
                            Ok(prepared)
                        };
                        match prepare() {
                            Ok(mut prepared) => {
                                prepared.base = pump.base + frames;
                                self.joined = Some((upcoming, prepared));
                                port.begin_span();
                                s.output.controls.extend_voice(self.epoch);
                            }
                            Err(e) => self.prefetch_error = Some((upcoming, e)),
                        }
                    }
                    if let Some((_, prepared)) = &mut self.joined {
                        let count = record.frames();
                        prepared.fill(port, self.mix, record, true, count)?;
                        if prepared.ended && prepared.converted == count {
                            s.output.controls.queued_voice(self.epoch);
                        }
                    }
                }
                if self.joined.is_none() {
                    s.output.controls.queued_voice(self.epoch);
                }
            }
            let base = pump.base;
            let mut frame = port.position().saturating_sub(base).min(frames);
            // An internal request boundary cannot release an effect. Keep
            // the jitter allowance for the last sample of each separate
            // device lease, including all pending speech before an action.
            if self.joined.is_none() && frame == frames && now < port.end_ns() + SECOND / 250 {
                frame = frame.saturating_sub(1)
            }
            if frame > 0 {
                p.presented(s.db, piece, frame, now, |start, end| {
                    port.audible(base + start, base + end)
                })?;
            }
        }
        if self.next.is_none()
            && self.repeat.is_none()
            && self.prefetch_error.is_none()
            && p.piece() == Some(piece)
            && let Some((future, text)) = p.voice_job(1)
        {
            let active = &self.active.as_ref().unwrap().key;
            let prior = p.contiguous(future).then_some(active.transformed.as_str());
            let map = self.aliases.apply(text);
            let key = self.settings.synthesis(&map.spoken, prior);
            if *active == key {
                self.repeat = Some((future, map));
            } else {
                // A prefetch error must not cut off the current sentence.
                match self.load(future, map, key, p.replay_mode(future.clip), s) {
                    Ok(load) => self.next = Some(load),
                    Err(err) => self.prefetch_error = Some((future, err)),
                }
            }
        }
        if let Some(next) = &mut self.next
            && next.problem.is_none()
            && let Err(err) = next.poll(s.db, self.settings.cache, &mut self.warning)
        {
            next.problem = Some(match err {
                Error::Invalid(msg) => msg,
                _ => "Could not prepare next utterance",
            });
            next.job = None;
        }
        Ok(())
    }
    pub fn tick(
        &mut self,
        now: u64,
        p: &mut Playback,
        mut s: Services<'_>,
    ) -> Result<Option<String>> {
        let result = self.advance(now, p, &mut s).and_then(|_| {
            // One callback can straddle two recordings. Transfer the
            // evidence for both sides before publishing a new caption.
            if self
                .joined
                .as_ref()
                .is_some_and(|(piece, _)| p.piece() == Some(*piece))
            {
                self.advance(now, p, &mut s)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            self.interrupt(s.output, p);
            if let Some(piece) = p.piece() {
                p.failed(s.db, piece, Failure::Speech)?;
            }
            return Ok(Some(e.to_string()));
        }
        Ok(self.warning.take())
    }
}
pub struct Services<'a> {
    pub output: &'a mut Output,
    pub db: &'a mut Store,
    pub providers: &'a Providers,
    pub keys: &'a Keys,
}

#[cfg(test)]
mod tests;
