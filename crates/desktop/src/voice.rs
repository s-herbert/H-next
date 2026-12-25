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
#[derive(Clone, Copy, Default)]
struct Start {
    frame: u64,
    pause_ns: u64,
}
impl Start {
    fn for_piece(playback: &Playback, piece: Piece, break_ms: u32) -> Self {
        Self {
            frame: 0,
            pause_ns: if playback.paragraph_break(piece) {
                u64::from(break_ms) * 1_000_000
            } else {
                0
            },
        }
    }
}
struct Pump {
    // The recording starts at 'base' on this device lease. After
    // recovery only the suffix from 'start' enters the new lease.
    base: u64,
    start: u64,
    tx: mpsc::SyncSender<(Vec<u8>, bool)>,
    rx: mpsc::Receiver<Vec<Sample>>,
    sent: usize,
    converted: u64,
    pending: Option<(Vec<u8>, bool)>,
    ended: bool,
    rate: Arc<AtomicU64>,
    head: std::vec::IntoIter<Sample>,
    // Device frames, including the intentional silence at the front.
    written: usize,
    silence: usize,
    hz: u32,
}
impl Pump {
    fn new(hz: u32, mix: Mix, at: Start) -> Result<Self> {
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
            start: at.frame,
            tx,
            rx,
            rate,
            sent: at.frame as usize * 2,
            converted: at.frame,
            pending: None,
            ended: false,
            head: Default::default(),
            written: 0,
            silence: (at.pause_ns * u64::from(hz) / SECOND) as usize,
            hz,
        })
    }
    fn remaining_pause_ns(&self, queued: usize, successor: usize) -> u64 {
        // Only the callback consumes frames. A successor can already be
        // queued behind this recording. Older entries may precede it,
        // so never restore more silence than the original break.
        let consumed = (self.written + successor).saturating_sub(queued);
        let left = self.silence.saturating_sub(consumed);
        (left as u64 * SECOND).div_ceil(u64::from(self.hz))
    }
    fn source_frame(&self, through: u64) -> u64 {
        self.start + through.saturating_sub(self.base)
    }
    fn device_frame(&self, frame: u64) -> u64 {
        self.base + frame.saturating_sub(self.start)
    }
    fn feed(&mut self, mix: Mix, r: &Recording, done: bool) -> Result<()> {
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
        Ok(())
    }
    fn fill(
        &mut self,
        port: &mut Port,
        mix: Mix,
        r: &Recording,
        done: bool,
        timed_through: u64,
    ) -> Result<()> {
        self.feed(mix, r, done)?;
        // Keep ~96ms in the quarter-second ring for responsive live changes.
        let available = port.space().saturating_sub(self.hz as usize * 154 / 1000);
        for _ in 0..available {
            if self.written < self.silence {
                if port.send([0.; 2], self.base) {
                    self.written += 1;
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
            if timed_through <= self.start
                || self
                    .head
                    .as_slice()
                    .first()
                    .is_some_and(|f| self.start + f.through > timed_through)
            {
                break;
            }
            if let Some(f) = self.head.next() {
                if !port.send(f.pcm, self.base + f.through) {
                    return Err(Error::Invalid("Audio buffer overrun"));
                }
                self.written += 1;
                self.converted = self.start + f.through;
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
    retry_cache: u64,
    pump: Option<Pump>,
    joined: Option<(Piece, Pump)>,
    restart: Option<Start>,
    epoch: u64,
    previous: Option<(Piece, String)>,
    #[cfg(test)]
    pub test_route: Option<String>,
}
enum AdvanceError {
    Speech(Error),
    Delivery(Error),
}
impl From<Error> for AdvanceError {
    fn from(error: Error) -> Self {
        Self::Speech(error)
    }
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
    /// Output has retired the old device. Keep both authorized jobs and
    /// their PCM even with caching disabled. Only the sample-rate-specific
    /// workers and the old device's through-frame coordinates are invalid.
    pub fn route_lost(&mut self, output: &Output, playback: &mut Playback) {
        let pump = self.pump.take();
        let joined = self.joined.take();
        let prior = self.restart.take();
        if let Some(load) = &self.active
            && let Some(from) = playback.restart_sentence(load.piece)
        {
            let mut start = prior
                .unwrap_or_else(|| Start::for_piece(playback, load.piece, self.settings.break_ms));
            start.frame = from;
            if let Some(pump) = pump {
                start.pause_ns = output
                    .retired_voice_queue()
                    .filter(|&(epoch, _)| epoch == self.epoch)
                    .map_or(0, |(_, queued)| {
                        let successor = joined.as_ref().map_or(0, |(_, next)| next.written);
                        pump.remaining_pause_ns(queued, successor)
                    });
            }
            self.restart = Some(start);
            self.epoch = output.controls.epoch(VOICE);
            output.controls.timing.record(Timing::Voice {
                epoch: self.epoch,
                cached: load.cached,
            });
            if load.job.is_none() && !load.dirty {
                output.controls.timing.record(Timing::Sealed {
                    epoch: self.epoch,
                    from: 0,
                    frames: load.record.frames() - from,
                });
            }
        }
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
        self.retry_cache = 0;
        self.pump = None;
        self.joined = None;
        self.restart = None;
        self.previous = None;
    }
    pub(crate) fn source_frame(&self, through: u64) -> u64 {
        self.pump
            .as_ref()
            .map_or(through, |pump| pump.source_frame(through))
    }
    pub(crate) fn device_frame(&self, frame: u64) -> u64 {
        self.pump
            .as_ref()
            .map_or(frame, |pump| pump.device_frame(frame))
    }
    fn advance(
        &mut self,
        now: u64,
        p: &mut Playback,
        s: &mut Services<'_>,
    ) -> std::result::Result<(), AdvanceError> {
        if p.awaiting_adjacent_speech() {
            // A pending presentation write temporarily leaves no playable
            // piece. Drain the authorized request and keep the previous PCM
            // for an identical successor. Only playback can release it.
            self.poll_prefetch(s);
            return Ok(());
        }
        if self
            .active
            .as_ref()
            .is_some_and(|x| p.piece() != Some(x.piece))
        {
            let old = self.active.take().unwrap();
            self.restart = None;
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
            if now < self.retry_cache {
                return Ok(());
            }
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
                return Err(e.into());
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
            return Err(Error::Invalid(e).into());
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
                    frames: frames - self.restart.unwrap_or_default().frame,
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
                let start = self
                    .restart
                    .unwrap_or_else(|| Start::for_piece(p, piece, self.settings.break_ms));
                self.pump = Some(Pump::new(rate, self.mix, start)?);
            }
            let pump = self.pump.as_mut().unwrap();
            let timed_through = p.timed_through(piece);
            if (cfg!(test) || s.output.controls.timing.active()) && timed_through > pump.start {
                s.output.controls.mark_ready(self.epoch, now);
            }
            pump.fill(port, self.mix, &load.record, sealed, timed_through)?;
            if pump.ended {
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
                        let start = Start::for_piece(p, upcoming, self.settings.break_ms);
                        let mut prepare = || -> Result<_> {
                            let mut prepared = Pump::new(rate, self.mix, start)?;
                            // Once all input is with the current worker, let
                            // its successor convert bounded blocks in parallel.
                            // Waiting for the last output block leaves only
                            // the device ring to cover worker startup jitter.
                            prepared.feed(self.mix, record, true)?;
                            let labels = map.align(&record.alignment, record.frames(), true);
                            if !p.join_recording(upcoming, record.frames(), labels)? {
                                return Err(Error::Invalid("Speech continuation changed"));
                            }
                            Ok(prepared)
                        };
                        match prepare() {
                            Ok(mut prepared) => {
                                prepared.base = pump.device_frame(frames);
                                self.joined = Some((upcoming, prepared));
                                s.output.controls.extend_voice(self.epoch);
                            }
                            Err(e) => self.prefetch_error = Some((upcoming, e)),
                        }
                    }
                    if pump.converted == frames
                        && let Some((_, prepared)) = &mut self.joined
                    {
                        // No successor PCM (or paragraph pause) may enter
                        // the ring before the last frame of the first piece.
                        if prepared.written == 0 {
                            port.begin_span();
                        }
                        let count = record.frames();
                        prepared.fill(port, self.mix, record, true, count)?;
                        if prepared.ended && prepared.converted == count {
                            s.output.controls.queued_voice(self.epoch);
                        }
                    }
                }
                if pump.converted == frames && self.joined.is_none() {
                    s.output.controls.queued_voice(self.epoch);
                }
            }
            let mut frame = pump.source_frame(port.position()).min(frames);
            // An internal request boundary cannot release an effect. Keep
            // the jitter allowance for the last sample of each separate
            // device lease, including all pending speech before an action.
            if self.joined.is_none() && frame == frames && now < port.end_ns() + SECOND / 250 {
                frame = frame.saturating_sub(1)
            }
            if frame > pump.start {
                p.presented(s.db, piece, frame, now, |start, end| {
                    start >= pump.start
                        && port.audible(pump.device_frame(start), pump.device_frame(end))
                })
                .map_err(AdvanceError::Delivery)?;
            }
        }
        if self.next.is_none()
            && self.repeat.is_none()
            && self.prefetch_error.is_none()
            && now >= self.retry_cache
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
                    Err(Error::Database(_)) => self.retry_cache = now.saturating_add(SECOND / 4),
                    Err(err) => self.prefetch_error = Some((future, err)),
                }
            }
        }
        self.poll_prefetch(s);
        Ok(())
    }
    fn poll_prefetch(&mut self, s: &mut Services<'_>) {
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
        match result {
            // A failed journal write leaves delivery pending. Retrying
            // must not turn it into failed speech or cancel later steps.
            Err(AdvanceError::Delivery(e)) => Err(e),
            // An unavailable cache is neither a miss nor a synthesis
            // failure. Keep the piece and its dependencies in place.
            Err(AdvanceError::Speech(e @ Error::Database(_))) => {
                self.retry_cache = now.saturating_add(SECOND / 4);
                Err(e)
            }
            Err(AdvanceError::Speech(e)) => {
                self.interrupt(s.output, p);
                if let Some(piece) = p.piece() {
                    p.failed(s.db, piece, Failure::Speech)?;
                }
                Ok(Some(e.to_string()))
            }
            Ok(()) => Ok(self.warning.take()),
        }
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
