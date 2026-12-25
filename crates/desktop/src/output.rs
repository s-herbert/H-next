//! Shared WASAPI output. Only plain frames, small commands and clock
//! observations cross the real-time boundary. No locks or heap work there.
use crate::timing::{Event as Timing, Tap};
use cpal::{
    FromSample, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use h_call::{
    audio::{Pair, PeakLimiter, SECOND, nanos},
    store::{Error, Result},
    voice_fx::{Preset, Returns},
};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
        mpsc,
    },
    time::Instant,
};

pub const VOICE: usize = 0;
pub const VIDEO: usize = 1;
#[cfg(feature = "media")]
pub const MUSIC: usize = 2;
const COUNT: usize = VIDEO + h_call::media::DECKS;
const DECLICK_MS: usize = 20;
const PAIR_PAUSE_MS: usize = 400;
const SIGNAL_CUT_MS: usize = 5;

struct Controls {
    generation: AtomicU64,
    // A full source is queued for this generation. Never infer an end
    // from a short packet or a temporarily empty decoder ring.
    queued: AtomicU64,
    gain: AtomicU32,
    peak: AtomicU32,
    held: AtomicBool,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(1),
            queued: AtomicU64::new(0),
            gain: AtomicU32::new(850),
            peak: AtomicU32::new(0),
            held: AtomicBool::new(false),
        }
    }
}
/// The UI and system stop path can revoke a generation even if the writer
/// is busy. A stale stop cannot interrupt a newly accepted voice.
#[derive(Default)]
pub struct Gates {
    pub timing: Tap,
    buses: [Controls; COUNT],
    held: AtomicBool,
    pair: AtomicU64,
    effect: AtomicU32,
    effect_epoch: AtomicU64,
    tail: AtomicBool,
    // The host and callback contend for the same single-use serial.
    // The urgent turn signal remains visible even if the owner is busy.
    pub stop_turn: Arc<AtomicU64>,
    pair_pending: AtomicU64,
    pair_seq: AtomicU64,
    pair_ack: AtomicU64,
    pair_level: AtomicU32,
    pair_peak: AtomicU32,
    pair_samples: AtomicU64,
    pair_active: AtomicBool,
    pair_held: AtomicBool,
    mute: AtomicBool,
    // Epochs prevent a late "all queued" for an old utterance from
    // releasing a short or mistimed fragment of the next one.
    ready_epoch: AtomicU64,
    ready_time: AtomicU64,
    voice_stream: AtomicU64,
    voice_gap: AtomicU64,
    voice_end_epoch: AtomicU64,
    voice_end_ns: AtomicU64,
    cut_epoch: AtomicU64,
    cut_ms: AtomicU64,
    master: AtomicU32,
}
impl Gates {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            master: AtomicU32::new(1000),
            pair_level: AtomicU32::new(1000),
            ..Default::default()
        })
    }
    pub fn cut(&self, bus: usize) -> u64 {
        self.buses[bus].generation.fetch_add(1, AcqRel) + 1
    }
    pub fn epoch(&self, bus: usize) -> u64 {
        self.buses[bus].generation.load(Acquire)
    }
    pub fn stop_if(&self, bus: usize, epoch: u64) -> bool {
        if self.buses[bus]
            .generation
            .compare_exchange(epoch, epoch + 1, AcqRel, Acquire)
            .is_err()
        {
            return false;
        }
        if bus == VOICE {
            self.cut_epoch.store(0, Release);
            self.cut_ms.store(crate::timing::stamp() as u64, Release);
            self.cut_epoch.store(epoch, Release);
            self.timing.record(Timing::Cut { epoch });
        }
        true
    }
    pub fn hold(&self, bus: usize, value: bool) {
        self.buses[bus].held.store(value, Release)
    }
    pub fn pause(&self, value: bool) {
        self.held.store(value, Release)
    }
    pub fn mute(&self, value: bool) {
        self.mute.store(value, Release);
        if value {
            self.end_tail()
        }
    }
    pub fn effect(&self) -> Preset {
        Preset::ALL[self.effect.load(Acquire) as usize]
    }
    pub fn set_effect(&self, value: Preset) {
        if self.effect.swap(value as u32, AcqRel) != value as u32 {
            self.end_tail()
        }
    }
    pub fn end_tail(&self) {
        self.effect_epoch.fetch_add(1, AcqRel);
        self.tail.store(false, Release)
    }
    pub fn ringing(&self) -> bool {
        self.tail.load(Acquire)
    }
    pub fn mark_ready(&self, epoch: u64, time: u64) {
        if self.ready_epoch.load(Acquire) != epoch {
            self.timing.record(Timing::Ready { epoch });
            self.ready_time.store(time, Release);
            self.ready_epoch.store(epoch, Release);
        }
    }
    pub fn expect_voice(&self, epoch: u64) {
        self.voice_stream.store(epoch, Release)
    }
    pub fn extend_voice(&self, epoch: u64) {
        let _ = self.buses[VOICE]
            .queued
            .compare_exchange(epoch, 0, AcqRel, Acquire);
    }
    pub fn queued_voice(&self, epoch: u64) {
        self.buses[VOICE].queued.store(epoch, Release)
    }
    #[cfg(any(feature = "media", test))]
    pub fn queued_media(&self, bus: usize, epoch: u64) {
        self.buses[bus].queued.store(epoch, Release)
    }
    pub fn voice_gap(&self) -> bool {
        self.voice_gap.load(Acquire) == self.epoch(VOICE)
    }
    pub fn peak(&self, bus: usize) -> u32 {
        self.buses[bus].peak.load(Relaxed)
    }
    pub fn volume(&self, bus: usize, milli: u32) {
        self.buses[bus].gain.store(milli.min(1000), Release)
    }
    pub fn master(&self, milli: u32) {
        self.master.store(milli.min(1000), Release)
    }
    pub fn pair_gain(&self, value: u32) {
        self.pair_level.store(value.min(1000), Release)
    }
    pub fn pair_peak(&self) -> u32 {
        self.pair_peak.load(Acquire)
    }
    pub fn pair_samples(&self) -> u64 {
        self.pair_samples.load(Acquire)
    }
    pub fn withdraw_pair(&self, serial: u64) -> bool {
        self.pair_pending
            .compare_exchange(serial, 0, AcqRel, Acquire)
            .is_ok()
    }
    #[cfg(test)]
    pub(crate) fn pending_pair(&self) -> bool {
        self.pair_pending.load(Acquire) != 0
    }
    pub fn pair_ack(&self, id: u64) -> bool {
        self.pair_ack.load(Acquire) == id
    }
    pub fn has_pair(&self) -> bool {
        self.pair_active.load(Acquire)
    }
    pub fn hold_pair(&self, held: bool) {
        self.pair_held.store(held, Release)
    }
    pub fn pair_held(&self) -> bool {
        self.pair_held.load(Acquire)
    }
    pub fn revoke_pair(&self) {
        self.pair_held.store(false, Release);
        self.pair_active.store(false, Release);
        self.pair_peak.store(0, Release);
        self.pair.fetch_add(1, AcqRel);
        self.pair_pending.store(0, Release);
    }
}
#[derive(Copy, Clone, Default)]
struct Frame {
    epoch: u64,
    pcm: [f32; 2],
    boundary: bool,
    through: u64, // end boundary in this source's units (samples or media time)
}
#[derive(Copy, Clone, Default)]
struct Mark {
    output_frame: u64,
    epoch: u64,
    audible: bool,
    time: u64,
    end: u64,
    from: u64,
    through: u64,
}
impl Mark {
    fn position(self, t: u64) -> u64 {
        if t >= self.end {
            return self.through;
        }
        self.from
            + ((self.through.saturating_sub(self.from) as u128
                * t.saturating_sub(self.time) as u128)
                / (self.end - self.time).max(1) as u128) as u64
    }
}
#[derive(Default)]
struct Health {
    started: AtomicBool,
    fault: AtomicBool,
    heartbeat: AtomicU64,
}

// Retarget from the instantaneous gain, including a reversal between two
// callbacks. Count device frames, independent of callback size or source rate.
struct Ramp {
    value: f32,
    target: f32,
    left: usize,
}
impl Ramp {
    fn steady(value: f32) -> Self {
        Self {
            value,
            target: value,
            left: 0,
        }
    }
    fn to(&mut self, target: f32, frames: usize) {
        if self.target != target {
            self.target = target;
            self.left = frames;
        }
    }
    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.value += (self.target - self.value) / self.left as f32;
            self.left -= 1;
        }
        self.value
    }
}

// A paused or cancelled bus cannot supply even one more frame. Release
// only the last mixed stereo value, never the queue or the effect history.
// Restarting during that release blends from the actual last output.
#[derive(Default)]
struct Declick {
    last: [f32; 2],
    from: [f32; 2],
    live: bool,
    duration: usize,
    left: usize,
}
impl Declick {
    fn switch(&mut self, live: bool, frames: usize) {
        if self.live != live {
            self.live = live;
            self.restart(frames);
        }
    }
    fn restart(&mut self, frames: usize) {
        self.from = self.last;
        self.duration = frames;
        self.left = frames;
    }
    fn render(&mut self, mut signal: [f32; 2]) -> [f32; 2] {
        if self.left != 0 {
            self.left -= 1;
            let previous = self.left as f32 / self.duration as f32;
            for (sample, from) in signal.iter_mut().zip(self.from) {
                *sample += (from - *sample) * previous;
            }
        }
        self.last = signal;
        signal
    }
}

struct Reader {
    queue: Consumer<Frame>,
    epoch: u64,
    through: u64,
    level: f32,
    ready: usize,
    consumed: usize,
    gain: f32,
    peak: f32,
    held: bool,
    end: Option<usize>,
    edge: usize,
    release: Ramp,
    declick: Declick,
}
impl Reader {
    fn begin(&mut self, controls: &Controls, frames: usize, paused: bool, fade: usize) -> u64 {
        let epoch = controls.generation.load(Acquire);
        self.gain = controls.gain.load(Relaxed) as f32 * 0.001;
        self.held = paused || controls.held.load(Acquire);
        if self.epoch != epoch {
            self.through = 0;
            self.epoch = epoch;
            self.level = self.gain;
            self.release = Ramp::steady(1.);
            self.declick.switch(false, fade);
        }
        // Limit work even after repeatedly skipping a full queue.
        for _ in 0..(frames * 2).max(128) {
            if self.queue.peek().is_ok_and(|p| p.epoch < epoch) {
                let _ = self.queue.pop();
            } else {
                break;
            }
        }
        let sealed = controls.queued.load(Acquire) == epoch;
        let available = if self.held || !self.queue.peek().is_ok_and(|p| p.epoch == epoch) {
            0
        } else {
            self.queue.slots()
        };
        self.ready = available.min(frames);
        self.end = sealed.then_some(available);
        if self.ready != 0 && !self.declick.live {
            // Give short clips room for both edges. Keep tiny impulses
            // quiet instead of snapping up to full gain for one sample.
            self.edge = if sealed && self.declick.left == 0 {
                (available / 2).clamp(fade / 10, fade)
            } else {
                fade
            };
        }
        if !sealed || available > self.edge {
            self.release.to(1., fade);
        }
        self.consumed = 0;
        self.peak = 0.;
        self.through
    }
    fn read(&mut self, step: f32) -> Option<Frame> {
        if self.ready == 0 {
            return None;
        }
        if !self.queue.peek().is_ok_and(|p| p.epoch == self.epoch) {
            self.ready = 0;
            return None;
        }
        let mut f = self.queue.pop().ok()?;
        self.ready -= 1;
        self.consumed += 1;
        if let Some(left) = &mut self.end {
            // A one-frame source only has room for the (attenuated)
            // attack. Suppressing that frame would erase it entirely.
            if *left <= self.edge && (*left > 1 || self.through != 0) {
                self.release.to(0., *left);
            }
            *left -= 1;
        }
        self.through = f.through;
        self.level += (self.gain - self.level).clamp(-step, step);
        let gain = self.level * self.release.next();
        f.pcm = f.pcm.map(|sample| sample * gain);
        Some(f)
    }
    fn frame(
        &mut self,
        mix: &mut [f32; 2],
        fx: Option<&mut Returns>,
        mute: bool,
        step: f32,
        fade: usize,
    ) -> bool {
        let frame = self.read(step);
        let boundary = frame.is_some_and(|f| f.boundary);
        if mute {
            self.declick = Declick::default();
            return boundary;
        }
        let live = !self.held && (frame.is_some() || fx.as_ref().is_some_and(|f| f.active()));
        self.declick
            .switch(live, if live { self.edge } else { fade });
        if !live && self.declick.left == 0 {
            return boundary;
        }
        let mut signal = frame.map_or([0.; 2], |f| f.pcm);
        let ringing = if live && let Some(fx) = fx {
            signal = fx.process(signal);
            fx.active()
        } else {
            false
        };
        let output = self.declick.render(signal);
        // A sealed source already tapered inside its own span. Only a
        // real effect return or unfinished crossfade can outlive it.
        if frame.is_some()
            && self.end == Some(0)
            && !ringing
            && (self.declick.left == 0 || self.declick.from == [0.; 2])
        {
            self.declick = Declick::default();
        }
        for (dst, sample) in mix.iter_mut().zip(output) {
            self.peak = self.peak.max(sample.abs());
            *dst += sample;
        }
        boundary
    }
}

#[derive(Copy, Clone)]
struct Tune {
    turn: u64,
    serial: u64,
    epoch: u64,
    hz: [f64; 2],
    level: f64,
    ramp: u32,
}

struct Callback {
    output_frame: u64,
    controls: Arc<Gates>,
    health: Arc<Health>,
    input: [Reader; COUNT],
    reports: Producer<[Mark; COUNT]>,
    tunes: Consumer<Tune>,
    pair: Pair,
    fx: Returns,
    effect_epoch: u64,
    pair_epoch: u64,
    pair_gain: f32,
    pair_pause: Ramp,
    pair_cut: Declick,
    limiter: PeakLimiter,
    rate: u32,
    clock: Calibration,
    master: f32,
}
/// The two instants returned by CPAL share a stream clock. Fit that
/// clock to the monotonic host only for this device generation.
#[derive(Default)]
struct Calibration {
    offset: Option<i128>,
    last: u64,
}
impl Calibration {
    fn predict(&mut self, now: u64, callback: u128, playback: u128) -> Option<u64> {
        if playback < callback || playback - callback > SECOND as u128 {
            return None;
        }
        let offset = i128::from(now) - callback as i128;
        let mapped = if let Some(previous) = self.offset {
            let error = offset - previous;
            if error.abs() > 200_000_000 {
                return None;
            }
            previous + (error / 16).clamp(-100_000, 100_000)
        } else {
            offset
        };
        self.offset = Some(mapped);
        let t = u64::try_from(mapped + playback as i128).ok()?;
        if t.saturating_add(50_000_000) < self.last {
            return None;
        }
        self.last = t;
        Some(t)
    }
}
impl Callback {
    fn write<T: SizedSample + FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
        now: u64,
        time: Option<u64>,
    ) {
        self.health.heartbeat.store(now, Release);
        if time.is_none() || self.health.fault.load(Acquire) {
            self.health.fault.store(true, Release);
            out.fill(T::EQUILIBRIUM);
            return;
        }
        let time = time.unwrap();
        self.health.started.store(true, Release);
        let count = out.len() / channels;
        let paused = self.controls.held.load(Acquire);
        let fade = self.rate as usize * DECLICK_MS / 1000;
        let effect_epoch = self.controls.effect_epoch.load(Acquire);
        if effect_epoch != self.effect_epoch {
            self.fx.reset(self.controls.effect());
            self.effect_epoch = effect_epoch;
        }
        let mute = self.controls.mute.load(Acquire);
        let step = 250.0 / self.rate as f32;
        let target = self.controls.master.load(Relaxed) as f32 / 1000.;
        let mut marks = [Mark::default(); COUNT];
        let mut voice_end = None;
        for (i, r) in self.input.iter_mut().enumerate() {
            let from = r.begin(&self.controls.buses[i], count, paused, fade);
            marks[i] = Mark {
                output_frame: self.output_frame,
                epoch: r.epoch,
                // Mute is applied at mix time. A word that straddles a
                // muted callback is never credited as completely spoken.
                audible: i == VOICE && !mute && target > 0. && r.gain > 0.,
                time,
                from,
                through: from,
                end: time,
            };
        }
        let voice = &mut self.input[VOICE];
        if !voice.held && self.controls.voice_stream.load(Acquire) == voice.epoch {
            let gap = self.controls.voice_gap.load(Relaxed) == voice.epoch;
            // A single late packet can be a few samples. Rebuild forty
            // milliseconds, or take the final short suffix immediately.
            // Keep the rest of the mix running on its own clocks.
            let sealed = voice.end.is_some();
            let ready = voice.queue.slots();
            if !sealed && (gap || voice.through == 0) && ready < self.rate as usize / 25 {
                voice.ready = 0;
            } else if !sealed && voice.through != 0 && voice.ready < count {
                self.controls.voice_gap.store(voice.epoch, Release);
            } else if gap {
                self.controls.voice_gap.store(0, Release);
            }
        }
        let owner = self.controls.pair.load(Acquire);
        if owner != self.pair_epoch {
            // Revoke the oscillator immediately. Only the last output
            // value survives for a short release. Repeat revocations
            // cannot extend it or advance the owner's sample counter.
            if self.pair.active() {
                self.pair_cut
                    .restart(self.rate as usize * SIGNAL_CUT_MS / 1000);
            }
            self.pair.clear();
            self.pair_epoch = owner
        }
        // Freeze signal time and automation immediately. During the
        // audible release only the two carrier phases keep advancing.
        let pair_held = paused || self.controls.pair_held();
        if !self.pair.active() {
            self.pair_pause = Ramp::steady(if pair_held { 0. } else { 1. });
        }
        self.pair_pause.to(
            if pair_held { 0. } else { 1. },
            self.rate as usize * PAIR_PAUSE_MS / 1000,
        );
        let mut confirmed = None;
        let mut peak = 0f32;
        let mut emitted = 0u64;
        let gain = self.controls.pair_level.load(Acquire) as f32 / 1000.;
        for _ in 0..16 {
            if paused {
                break;
            }
            let Ok(cmd) = self.tunes.pop() else { break };
            if cmd.epoch == owner
                && (cmd.turn == 0 || self.controls.stop_turn.load(Acquire) != cmd.turn)
                && self.controls.withdraw_pair(cmd.serial)
            {
                if cmd.level == 0. {
                    self.pair.fade(cmd.ramp)
                } else {
                    self.pair.tune(cmd.hz, cmd.level, cmd.ramp, self.rate);
                }
                confirmed = Some(cmd.serial);
            }
        }
        for (index, frame) in out.chunks_exact_mut(channels).enumerate() {
            let mut mix = [0.; 2];
            let before = self.input[VOICE].through;
            if self.input[VOICE].frame(&mut mix, Some(&mut self.fx), mute, step, fade) && index > 0
            {
                // A stretch hop can change the slope of the source
                // clock. Its first sample can also follow a break in
                // the middle of this very device buffer.
                let boundary = time + nanos(index as u64, self.rate);
                let m = &mut marks[VOICE];
                if before > m.from {
                    let mut early = [Mark::default(); COUNT];
                    early[VOICE] = Mark {
                        through: before,
                        end: boundary,
                        ..*m
                    };
                    if m.audible {
                        voice_end = Some(boundary);
                    }
                    if self.reports.push(early).is_err() {
                        self.health.fault.store(true, Release);
                    }
                }
                m.output_frame = self.output_frame + index as u64;
                m.from = before;
                m.time = boundary;
            }
            for r in &mut self.input[1..] {
                r.frame(&mut mix, None, false, step, fade);
            }
            let mut stereo = [0.; 2];
            if self.pair.active() && (!pair_held || self.pair_pause.left != 0) {
                self.pair_gain += (gain - self.pair_gain).clamp(-step, step);
                if pair_held {
                    self.pair.coast(&mut stereo, self.rate);
                } else {
                    self.pair.mix(&mut stereo, self.rate);
                    emitted += 1;
                }
                let level = self.pair_gain * self.pair_pause.next();
                for tone in &mut stereo {
                    *tone *= level;
                    peak = peak.max(tone.abs());
                }
            } else if !pair_held {
                self.pair_gain = gain;
            }
            for (sample, tone) in mix.iter_mut().zip(self.pair_cut.render(stereo)) {
                *sample += tone;
            }
            self.master += (target - self.master).clamp(-step, step);
            let mix = self.limiter.process(mix.map(|v| v * self.master));
            if channels == 1 {
                frame[0] = T::from_sample((mix[0] + mix[1]) * 0.5);
            } else {
                frame[0] = T::from_sample(mix[0]);
                frame[1] = T::from_sample(mix[1]);
                frame[2..].fill(T::EQUILIBRIUM);
            }
        }
        self.output_frame += count as u64;
        if self.controls.effect_epoch.load(Acquire) == effect_epoch {
            self.controls.tail.store(self.fx.active(), Release);
        }
        if self.controls.pair.load(Acquire) == owner {
            self.controls.pair_samples.fetch_add(emitted, Relaxed);
            self.controls.pair_active.store(self.pair.active(), Release);
            self.controls
                .pair_peak
                .store((peak * 1000.) as u32, Release);
            if let Some(id) = confirmed {
                self.controls.pair_ack.store(id, Release);
            }
        }
        let mut active = false;
        for (i, r) in self.input.iter().enumerate() {
            let peak = &self.controls.buses[i].peak;
            let previous = peak.load(Relaxed);
            peak.store(
                ((r.peak * 1000.) as u32).max(
                    previous.saturating_sub((count * 3000 / self.rate as usize).max(1) as u32),
                ),
                Relaxed,
            );
            let m = &mut marks[i];
            m.through = r.through;
            if m.through > m.from {
                m.end = time + nanos(r.consumed as u64, self.rate);
                active = true
            }
        }
        let voice = &marks[VOICE];
        if voice.audible && voice.through > voice.from {
            voice_end = Some(voice.end);
        }
        if let Some(end) = voice_end {
            // A following paragraph pause can leave only the earlier
            // part of this callback with any speech frames.
            // Publish only a complete epoch/time pair. A cancellation
            // races the next callback and cannot wait for the UI journal.
            self.controls.voice_end_epoch.store(0, Release);
            self.controls.voice_end_ns.store(end, Release);
            self.controls.voice_end_epoch.store(voice.epoch, Release);
        }
        if active && self.reports.push(marks).is_err() {
            // A discontinuity must never release a dependent action.
            self.health.fault.store(true, Release);
        }
    }
}

/// A small immutable window of already submitted voice buffers for the
/// last draw after swapchain acquisition. Four reports cover the usual
/// refresh interval. Smaller packets simply stop projection sooner.
#[derive(Clone, Copy, Default)]
pub(crate) struct Projection {
    sampled: u64,
    position: u64,
    spans: [Mark; 4],
}
impl Projection {
    fn source(&self, time: u64) -> u64 {
        let mut at = self.position;
        for mark in &self.spans {
            if mark.end == 0 || time < mark.time {
                break;
            }
            at = at.max(mark.position(time));
            if time < mark.end {
                break;
            }
        }
        at
    }
    pub fn elapsed(&self, onset: u64, target: u64) -> u64 {
        let start = onset.max(self.sampled);
        let end = target.min(self.sampled.saturating_add(30_000_000));
        if start >= end {
            return 0;
        }
        self.source(end).saturating_sub(self.source(start))
    }
}

pub struct Port {
    next_boundary: bool,
    queue: Producer<Frame>,
    pending: VecDeque<Mark>,
    voiced: VecDeque<std::ops::Range<u64>>,
    epoch: u64,
    at: u64,
    end: u64,
}
impl Port {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn space(&self) -> usize {
        self.queue.slots()
    }
    pub fn begin_span(&mut self) {
        self.next_boundary = true;
    }
    pub fn send(&mut self, pcm: [f32; 2], through: u64) -> bool {
        self.queue
            .push(Frame {
                epoch: self.epoch,
                boundary: std::mem::take(&mut self.next_boundary),
                pcm,
                through,
            })
            .is_ok()
    }
    pub fn position(&self) -> u64 {
        self.at
    }
    pub fn audible(&self, start: u64, end: u64) -> bool {
        if end > self.at || start >= end {
            return false;
        }
        let i = self.voiced.partition_point(|r| r.end <= start);
        self.voiced
            .get(i)
            .is_some_and(|r| r.start <= start && r.end >= end)
    }
    pub fn projection(&self, sampled: u64) -> Projection {
        let mut span = Projection {
            sampled,
            position: self.projected(sampled),
            ..Default::default()
        };
        for (dst, mark) in span
            .spans
            .iter_mut()
            .zip(self.pending.iter().filter(|m| m.end > sampled))
        {
            *dst = *mark;
        }
        span
    }
    pub fn projected(&self, time: u64) -> u64 {
        let mut at = self.at;
        for m in &self.pending {
            if time < m.time {
                break;
            }
            at = at.max(m.position(time));
            if time < m.end {
                break;
            }
        }
        at
    }
    /// First estimated presentation of a particular through-frame count.
    /// A future picture may use already submitted audio, never samples that
    /// are still waiting for a device callback.
    pub fn deadline(&self, through: u64) -> Option<u64> {
        if through <= self.at {
            return Some(0);
        }
        let mark = self.pending.iter().find(|m| m.through >= through)?;
        let offset = (u128::from(through.saturating_sub(mark.from))
            * u128::from(mark.end - mark.time))
        .div_ceil(u128::from(mark.through - mark.from));
        Some(mark.time.saturating_add(offset as u64))
    }
    pub fn end_ns(&self) -> u64 {
        self.end
    }
    fn reset(&mut self, epoch: u64) {
        self.pending.clear();
        self.voiced.clear();
        self.next_boundary = true;
        self.epoch = epoch;
        self.at = 0;
        self.end = 0;
    }
    fn observe(&mut self, mut m: Mark) -> bool {
        if m.epoch != self.epoch || m.through <= m.from {
            return true;
        }
        // Overlapping estimates under jitter must not leap ahead. Adjust
        // this block, without repeatedly adding device latency.
        if self.end > m.time {
            m.end += self.end - m.time;
            m.time = self.end
        }
        self.end = m.end;
        if self.pending.len() >= 512 {
            return false;
        }
        if m.audible {
            if let Some(prev) = self.voiced.back_mut().filter(|r| r.end == m.from) {
                prev.end = m.through
            } else {
                // Retain enough evidence for alignment arriving late. On
                // overflow forget the oldest interval conservatively.
                if self.voiced.len() >= 1024 {
                    self.voiced.pop_front();
                }
                self.voiced.push_back(m.from..m.through)
            }
        }
        self.pending.push_back(m);
        true
    }
    fn advance(&mut self, now: u64) {
        while let Some(m) = self.pending.front() {
            if now < m.time {
                break;
            }
            self.at = self.at.max(m.position(now));
            if now < m.end {
                break;
            }
            self.pending.pop_front();
        }
    }
}

pub struct Device {
    _stream: Option<cpal::Stream>,
    pub rate: u32,
    pub channels: usize,
    ports: [Port; COUNT],
    reports: Consumer<[Mark; COUNT]>,
    tunes: Producer<Tune>,
    controls: Arc<Gates>,
    health: Arc<Health>,
}
impl Device {
    fn build(rate: u32, channels: usize, controls: Arc<Gates>, now: u64) -> (Self, Callback) {
        let (reports, rx) = RingBuffer::new(512);
        let (tunes, commands) = RingBuffer::new(16);
        let health = Arc::new(Health::default());
        health.heartbeat.store(now, Release);
        let rings: [_; COUNT] = std::array::from_fn(|_| RingBuffer::new(rate as usize / 4));
        let (tx, readers): (Vec<_>, Vec<_>) = rings.into_iter().unzip();
        let ports = tx
            .into_iter()
            .enumerate()
            .map(|(i, queue)| Port {
                next_boundary: true,
                queue,
                epoch: controls.epoch(i),
                at: 0,
                end: 0,
                pending: VecDeque::with_capacity(64),
                voiced: VecDeque::new(),
            })
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .unwrap();
        let input = readers
            .into_iter()
            .map(|queue| Reader {
                queue,
                epoch: 0,
                through: 0,
                level: 0.,
                gain: 0.,
                peak: 0.,
                ready: 0,
                consumed: 0,
                held: false,
                end: None,
                edge: rate as usize * DECLICK_MS / 1000,
                release: Ramp::steady(1.),
                declick: Declick::default(),
            })
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .unwrap();
        let cb = Callback {
            output_frame: 0,
            rate,
            health: health.clone(),
            controls: controls.clone(),
            input,
            reports,
            tunes: commands,
            pair: Pair::default(),
            fx: Returns::new(rate),
            effect_epoch: u64::MAX,
            pair_epoch: 0,
            pair_gain: 1.,
            pair_pause: Ramp::steady(1.),
            pair_cut: Declick::default(),
            limiter: PeakLimiter::new(rate),
            clock: Calibration::default(),
            master: 1.,
        };
        (
            Self {
                rate,
                channels,
                health,
                controls,
                _stream: None,
                ports,
                reports: rx,
                tunes,
            },
            cb,
        )
    }
    fn open(controls: Arc<Gates>, origin: Instant) -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(Error::Invalid("No audio output device"))?;
        let config = device
            .default_output_config()
            .map_err(|_| Error::Invalid("Cannot negotiate audio"))?;
        let rate = config.sample_rate();
        let channels = config.channels() as usize;
        if !(16_000..=192_000).contains(&rate) || !(1..=16).contains(&channels) {
            return Err(Error::Invalid("Unsupported device format"));
        }
        let (mut this, callback) =
            Self::build(rate, channels, controls, origin.elapsed().as_nanos() as u64);
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => connect::<f32>(&device, config.into(), callback, origin),
            cpal::SampleFormat::I16 => connect::<i16>(&device, config.into(), callback, origin),
            cpal::SampleFormat::I32 => connect::<i32>(&device, config.into(), callback, origin),
            cpal::SampleFormat::F64 => connect::<f64>(&device, config.into(), callback, origin),
            _ => return Err(Error::Invalid("Unsupported output sample format")),
        }?;
        stream
            .play()
            .map_err(|_| Error::Invalid("Audio device rejected playback"))?;
        this._stream = Some(stream);
        Ok(this)
    }
    pub fn tune(
        &mut self,
        hz: [f64; 2],
        level: f64,
        ramp_ms: u32,
        turn: Option<u64>,
    ) -> Result<u64> {
        if self.channels < 2
            || !(0.0..=0.25).contains(&level)
            || ramp_ms > 10_000
            || !hz.iter().all(|f| (15.0..=2000.0).contains(f))
        {
            return Err(Error::Invalid("Unsupported stereo signal"));
        }
        let serial = self.controls.pair_seq.fetch_add(1, AcqRel) + 1;
        let epoch = self.controls.pair.load(Acquire);
        self.controls
            .pair_pending
            .compare_exchange(0, serial, AcqRel, Acquire)
            .map_err(|_| Error::Invalid("Stereo command awaiting output"))?;
        if self
            .tunes
            .push(Tune {
                serial,
                turn: turn.unwrap_or_default(),
                epoch,
                hz,
                level,
                ramp: (self.rate as u64 * ramp_ms as u64 / 1000) as u32,
            })
            .is_err()
        {
            self.controls.withdraw_pair(serial);
            return Err(Error::Invalid("Stereo control queue full"));
        }
        Ok(serial)
    }
    pub fn port(&mut self, bus: usize) -> &mut Port {
        let epoch = self.controls.epoch(bus);
        if self.ports[bus].epoch != epoch {
            self.ports[bus].reset(epoch)
        }
        &mut self.ports[bus]
    }
    fn poll(&mut self, now: u64) -> Result<()> {
        if self.health.fault.load(Acquire)
            || now.saturating_sub(self.health.heartbeat.load(Acquire)) > SECOND * 2
        {
            return Err(Error::Invalid("Output route lost or timing unreliable"));
        }
        while let Ok(marks) = self.reports.pop() {
            for (i, m) in marks.into_iter().enumerate() {
                if i == VOICE && m.through > m.from && self.controls.timing.active() {
                    let rate = self.rate;
                    let port = self.port(i);
                    let current = port.epoch == m.epoch;
                    let predicted_ns = if current {
                        m.time.max(port.end)
                    } else {
                        m.time
                    };
                    let duration = m.end - m.time;
                    let frames = (duration * rate as u64 + SECOND / 2) / SECOND;
                    self.controls.timing.record(Timing::Span {
                        epoch: m.epoch,
                        from: m.from,
                        through: m.through,
                        output_frame: m.output_frame,
                        frames,
                        rate,
                        predicted_ns,
                        end_ns: predicted_ns + duration,
                        unmuted: m.audible,
                        current,
                    });
                }
                if !self.port(i).observe(m) {
                    return Err(Error::Invalid("Output position history overflow"));
                }
            }
        }
        for port in &mut self.ports {
            port.advance(now)
        }
        Ok(())
    }
}
fn connect<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    mut cb: Callback,
    origin: Instant,
) -> Result<cpal::Stream> {
    let channels = config.channels as usize;
    let health = cb.health.clone();
    dev.build_output_stream(
        config,
        move |out: &mut [T], meta| {
            let now = origin.elapsed().as_nanos() as u64;
            let t = meta.timestamp();
            let predicted = cb
                .clock
                .predict(now, t.callback.as_nanos(), t.playback.as_nanos());
            cb.write(out, channels, now, predicted);
        },
        move |e| {
            if !matches!(e.kind(), cpal::ErrorKind::RealtimeDenied) {
                health.fault.store(true, Release)
            }
        },
        None,
    )
    .map_err(|_| Error::Invalid("Could not open audio output"))
}

mod route;
pub(crate) use route::Route;

/// Opening and closing the route are allowed to block only on the adapter
/// thread. No CPAL access at all until an explicit audio source needs it.
pub struct Output {
    pub controls: Arc<Gates>,
    pub device: Option<Device>,
    connecting: Option<(u64, mpsc::Receiver<Result<Device>>)>,
    origin: Instant,
    last_use: u64,
    recovery: Option<route::Recovery>,
    retired_voice: Option<(u64, usize)>,
}
impl Output {
    pub fn new(controls: Arc<Gates>, origin: Instant) -> Self {
        Self {
            controls,
            origin,
            device: None,
            connecting: None,
            last_use: 0,
            recovery: None,
            retired_voice: None,
        }
    }
    pub fn poll(&mut self, now: u64, needed: bool) -> Result<()> {
        if needed {
            self.last_use = now
        }
        if let Some((opened, rx)) = &self.connecting {
            match rx.try_recv() {
                Ok(result) => {
                    self.connecting = None;
                    self.device = Some(result?)
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.connecting = None;
                    return Err(Error::Invalid("Audio initialization failed"));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    // Retain this handle until the driver returns, so
                    // retries cannot pile up blocked device threads.
                    if needed && now.saturating_sub(*opened) > 5 * SECOND {
                        return Err(Error::Invalid("Timed out opening audio output"));
                    }
                    return Ok(());
                }
            }
        }
        if let Some(dev) = &mut self.device {
            let status = dev.poll(now);
            if status.is_err() || (!needed && now.saturating_sub(self.last_use) > SECOND * 2) {
                self.close();
            }
            status?;
        } else if needed {
            if cfg!(test) {
                return Err(Error::Invalid("Test output must use an injected device"));
            }
            let controls = self.controls.clone();
            let origin = self.origin;
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("open-output".into())
                .spawn(move || {
                    let _ = tx.send(Device::open(controls, origin));
                })?;
            self.connecting = Some((now, rx));
        }
        Ok(())
    }
    pub fn speech_cut(&self, epoch: u64) -> h_call::store::SpeechCut {
        let wall = crate::timing::stamp();
        let now = self.origin.elapsed().as_nanos() as i128;
        let read = |tag: &AtomicU64, value: &AtomicU64| -> Option<u64> {
            if tag.load(Acquire) != epoch {
                return None;
            }
            let v = value.load(Acquire);
            (tag.load(Acquire) == epoch).then_some(v)
        };
        let g = &self.controls;
        let requested_ms = read(&g.cut_epoch, &g.cut_ms).map_or(wall, |ms| ms as i64);
        let estimated_output_end_ms = read(&g.voice_end_epoch, &g.voice_end_ns)
            .map(|t| wall.saturating_add(((i128::from(t) - now) / 1_000_000) as i64));
        h_call::store::SpeechCut {
            requested_ms,
            estimated_output_end_ms,
        }
    }
    pub fn running(&self) -> bool {
        self.device.is_some() || self.connecting.is_some()
    }
    /// The final producer-side count includes any paragraph silence
    /// still waiting for the callback. Only use it for the matching epoch.
    pub fn retired_voice_queue(&self) -> Option<(u64, usize)> {
        self.retired_voice
    }
    fn close(&mut self) {
        if let Some(device) = &self.device {
            // Closing the driver is asynchronous. A late callback from a
            // retiring route must only zero its own buffer.
            device.health.fault.store(true, Release);
            let port = &device.ports[VOICE];
            self.retired_voice = Some((port.epoch, port.queue.buffer().capacity() - port.space()));
        }
        for i in 0..COUNT {
            self.controls.cut(i);
        }
        self.controls.revoke_pair();
        self.controls.end_tail();
        if let Some(device) = self.device.take() {
            let _ = std::thread::Builder::new()
                .name("close-output".into())
                .spawn(move || drop(device));
        }
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        self.close()
    }
}

#[cfg(test)]
pub(crate) struct Fake(Callback, pub u64);
#[cfg(test)]
impl Fake {
    /// The live controller can have been running for seconds before a test
    /// needs sound. Start both the callback and idle clocks at attachment.
    /// Deterministic mixer tests use attach() with their own zero-based clock.
    pub fn attach_live(output: &mut Output, rate: u32) -> Self {
        let mut driver = Self::attach(output, rate);
        driver.1 = output.origin.elapsed().as_nanos() as u64;
        output.last_use = driver.1;
        driver
    }
    pub fn attach(output: &mut Output, rate: u32) -> Self {
        let (device, cb) = Device::build(
            rate,
            2,
            output.controls.clone(),
            output.origin.elapsed().as_nanos() as u64,
        );
        output.device = Some(device);
        Self(cb, 0)
    }
    pub fn write(&mut self, out: &mut [f32], delay: u64) {
        self.0.write(out, 2, self.1, Some(self.1 + delay));
        self.1 += nanos((out.len() / 2) as u64, self.0.rate)
    }
    #[cfg(feature = "media")]
    pub fn video_queued(&self) -> usize {
        self.0.input[VIDEO].queue.slots()
    }
    #[cfg(feature = "media")]
    pub fn video_span(&self) -> (u64, u64, usize) {
        let v = &self.0.input[VIDEO];
        (v.epoch, v.through, v.consumed)
    }
    pub fn controls(&self) -> Arc<Gates> {
        self.0.controls.clone()
    }
    pub fn ready_time(&self, epoch: u64) -> Option<u64> {
        let c = &self.0.controls;
        (c.ready_epoch.load(Acquire) == epoch).then(|| c.ready_time.load(Acquire))
    }
    pub fn voice_span(&self) -> (u64, u64, usize) {
        let v = &self.0.input[VOICE];
        (v.epoch, v.through, v.consumed)
    }
    pub fn disconnect(&self) {
        self.0.health.fault.store(true, Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_late_fixture_attachment_has_its_own_idle_window() -> Result<()> {
        let mut out = Output::new(
            Gates::new(),
            Instant::now() - std::time::Duration::from_secs(5),
        );
        let mut driver = Fake::attach_live(&mut out, 48_000);
        let start = driver.1;
        assert!(start >= 5 * SECOND);
        driver.write(&mut [0.; 960], 10_000_000);
        out.poll(start, false)?;
        assert!(out.device.is_some());
        // Continue supplying callbacks. The normal idle close still applies.
        driver.1 = start + 2 * SECOND + 1;
        driver.write(&mut [0.; 960], 10_000_000);
        out.poll(driver.1, false)?;
        assert!(out.device.is_none());
        Ok(())
    }

    #[test]
    fn presentation_deadlines_have_no_projection_past_submitted_audio() {
        let mut out = Output::new(Gates::new(), Instant::now());
        let _fake = Fake::attach(&mut out, 48_000);
        let port = out.device.as_mut().unwrap().port(VOICE);
        for (from, through, time, end) in [
            (0, 320, 1_000_000, 11_000_000),
            (320, 720, 19_000_000, 29_000_000),
        ] {
            assert!(port.observe(Mark {
                output_frame: 0,
                epoch: port.epoch(),
                audible: true,
                time,
                end,
                from,
                through
            }));
        }
        for frame in 1..=720 {
            let instant = port.deadline(frame).unwrap();
            assert!(port.projected(instant - 1) < frame && port.projected(instant) >= frame);
        }
        assert_eq!(port.deadline(721), None);
        let span = port.projection(6_000_000);
        assert_eq!(span.elapsed(0, 1_000_000), 0);
        assert_eq!(span.elapsed(0, 11_000_000), 160);
        assert_eq!(span.elapsed(0, 18_000_000), 160);
        assert_eq!(span.elapsed(13_000_000, 19_000_000), 0);
        assert_eq!(span.elapsed(19_000_000, 24_000_000), 200);
        assert_eq!(span.elapsed(19_000_000, 2_000_000_000), 400);
        assert_eq!(port.position(), 0);
        port.advance(15_000_000);
        assert_eq!(port.deadline(320), Some(0));
        assert!(port.deadline(321).unwrap() > 19_000_000);
        let stale = port.epoch();
        let next = out.controls.cut(VOICE);
        // The new cue may be prepared before the callback observes a cut.
        let port = out.device.as_mut().unwrap().port(VOICE);
        assert_eq!(port.epoch(), next);
        assert!(port.observe(Mark {
            output_frame: 0,
            epoch: stale,
            audible: true,
            time: 29_000_000,
            end: 34_000_000,
            from: 720,
            through: 880
        }));
        assert_eq!(port.deadline(321), None);
        assert_eq!(port.projected(35_000_000), 0);
    }
    #[test]
    fn stop_withdraws_only_the_matching_unclaimed_tune() -> Result<()> {
        let controls = Gates::new();
        let mut out = Output::new(controls.clone(), Instant::now());
        let mut fake = Fake::attach(&mut out, 48_000);
        let device = out.device.as_mut().unwrap();
        let first = device.tune([130., 137.], 0.1, 0, Some(55))?;
        controls.stop_turn.store(55, Release);
        let mut block = [0.; 960];
        fake.write(&mut block, 0);
        assert_eq!(block, [0.; 960]);
        assert!(!controls.pair_ack(first) && controls.pending_pair());
        assert!(controls.withdraw_pair(first));
        let accepted = device.tune([130., 137.], 0.1, 0, Some(56))?;
        fake.write(&mut block, 0);
        assert!(controls.pair_ack(accepted));
        assert!(!controls.withdraw_pair(accepted));
        assert!(controls.has_pair() && controls.pair_samples() > 0);
        let retune = device.tune([170., 173.], 0.1, 0, Some(56))?;
        assert!(!controls.withdraw_pair(first));
        assert!(controls.withdraw_pair(retune));
        let fade = device.tune([130., 137.], 0., 1, Some(56))?;
        controls.stop_turn.store(56, Release);
        fake.write(&mut block, 0);
        assert!(controls.withdraw_pair(fade));
        assert!(controls.has_pair());
        assert!(block[480..].iter().any(|x| *x > 0.01));
        let manual = device.tune([130., 137.], 0., 1, None)?;
        fake.write(&mut block, 0);
        assert!(controls.pair_ack(manual));
        assert!(!controls.has_pair());
        Ok(())
    }
    #[test]
    fn rebuffer_waits_for_a_useful_span_or_the_actual_tail() -> Result<()> {
        for hz in [44_100, 48_000] {
            let gates = Gates::new();
            let mut out = Output::new(gates.clone(), Instant::now());
            let mut fake = Fake::attach(&mut out, hz);
            let epoch = gates.epoch(VOICE);
            gates.expect_voice(epoch);
            let n = hz as usize / 100;
            let mut block = vec![0.; n * 2];
            let mut feed = |a: usize, b: usize| {
                let d = out.device.as_mut().unwrap();
                for i in a + 1..=b {
                    assert!(d.port(VOICE).send([0.25, 0.], i as u64));
                    assert!(d.port(VIDEO).send([0., 0.1], i as u64));
                }
            };
            feed(0, n);
            fake.write(&mut block, 0);
            assert_eq!(fake.voice_span().1, 0);
            assert!(!gates.voice_gap());
            feed(n, n * 5);
            for _ in 0..5 {
                fake.write(&mut block, 0);
            }
            gates.hold(VOICE, true);
            fake.write(&mut block, 0);
            assert!(!gates.voice_gap());
            gates.hold(VOICE, false);
            fake.write(&mut block, 0);
            assert!(gates.voice_gap());
            feed(n * 5, n * 6);
            gates.queued_voice(epoch - 1);
            fake.write(&mut block, 0);
            assert_eq!(fake.voice_span().1, n as u64 * 5);
            assert!(
                block
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|f| f[0] == 0. && f[1] > 0.)
            );
            feed(n * 6, n * 9);
            for _ in 0..4 {
                fake.write(&mut block, 0);
            }
            assert_eq!(fake.voice_span().1, n as u64 * 9);
            assert!(!gates.voice_gap());
            fake.write(&mut block, 0);
            assert!(gates.voice_gap());
            feed(n * 9, n * 9 + 17);
            gates.queued_voice(epoch);
            fake.write(&mut block, 0);
            assert_eq!(fake.voice_span().1, n as u64 * 9 + 17);
            assert!(!gates.voice_gap());
            out.poll(fake.1, true)?;
            assert_eq!(
                out.device.as_mut().unwrap().port(VOICE).position(),
                n as u64 * 9 + 17
            );
        }
        Ok(())
    }
    #[test]
    fn a_dialogue_hold_freezes_voice_and_its_tail_without_holding_video() {
        let gates = Gates::new();
        gates.set_effect(Preset::Ethereal);
        let mut output = Output::new(gates.clone(), Instant::now());
        let mut fake = Fake::attach(&mut output, 48_000);
        let dev = output.device.as_mut().unwrap();
        for n in 1..=1440 {
            assert!(dev.port(VOICE).send([0.25, 0.], n));
            assert!(dev.port(VIDEO).send([0., 0.1], n));
        }
        let mut block = [0.; 960];
        fake.write(&mut block, 0);
        gates.hold(VOICE, true);
        fake.write(&mut block, 0);
        assert_eq!(fake.voice_span(), (gates.epoch(VOICE), 480, 0));
        assert_eq!(fake.0.input[VIDEO].through, 960);
        assert!(block[0].abs() > block[958].abs() && block[959] > 0.);
        gates.pause(true);
        fake.write(&mut [0.; 1920], 0);
        fake.write(&mut block, 0);
        assert!(block.iter().all(|x| *x == 0.));
        assert!(gates.ringing());
        assert_eq!(fake.0.input[VIDEO].through, 960);
        gates.pause(false);
        fake.write(&mut block, 0);
        assert!(
            block
                .as_chunks::<2>()
                .0
                .iter()
                .all(|f| f[0] == 0. && f[1] > 0.)
        );
        gates.hold(VOICE, false);
        fake.write(&mut block, 0);
        assert_eq!(fake.voice_span(), (gates.epoch(VOICE), 960, 480));
        assert!(block.as_chunks::<2>().0.iter().any(|f| f[0] != 0.));
    }
    #[test]
    fn presenter_obeys_latency_gaps_and_per_bus_generations() {
        let gates = Gates::new();
        let mut output = Output::new(gates.clone(), Instant::now());
        let mut fake = Fake::attach(&mut output, 48_000);
        let dev = output.device.as_mut().unwrap();
        for n in 1..=720 {
            assert!(dev.port(VOICE).send([0.4; 2], n * 2 / 3));
            assert!(dev.port(VIDEO).send([0., 0.1], n));
        }
        gates.queued_voice(gates.epoch(VOICE));
        let mut block = [0.; 960];
        gates.mute(true);
        gates.hold(VIDEO, true);
        fake.write(&mut block, 20_000_000);
        assert!(block.iter().all(|x| *x == 0.));
        dev.poll(10_000_000).unwrap();
        assert_eq!(dev.port(VOICE).position(), 0);
        gates.pause(true);
        fake.write(&mut block, 20_000_000);
        dev.poll(25_000_000).unwrap();
        assert_eq!(dev.port(VOICE).position(), 160);
        gates.pause(false);
        gates.hold(VIDEO, false);
        gates.mute(false);
        fake.write(&mut block, 20_000_000);
        assert!(block[0] > 0. && block[900] == 0. && block[901] > 0.);
        dev.poll(39_000_000).unwrap();
        assert_eq!(dev.port(VOICE).position(), 320);
        dev.poll(45_000_000).unwrap();
        assert_eq!(dev.port(VOICE).position(), 480);
        assert_eq!(dev.port(VIDEO).position(), 240);
        assert!(!dev.port(VOICE).audible(0, 160));
        assert!(!dev.port(VOICE).audible(290, 340));
        assert!(dev.port(VOICE).audible(320, 480));
        assert!(!dev.port(VOICE).audible(360, 481));
        gates.cut(VIDEO);
        fake.write(&mut block, 20_000_000);
        dev.poll(62_000_000).unwrap();
        assert_eq!(dev.port(VIDEO).position(), 0);
        assert_eq!(dev.port(VOICE).position(), 480);
        assert!(block[1] > block[959] && block[959] > 0.);
        fake.write(&mut block, 20_000_000);
        fake.write(&mut block, 20_000_000);
        assert!(block.iter().all(|x| *x == 0.));
        fake.disconnect();
        assert!(output.poll(64_000_000, true).is_err());
        assert!(output.device.is_none());
    }
    #[test]
    fn mute_and_master_zero_are_evidence_from_the_callback_not_the_ui() {
        let gates = Gates::new();
        let (mut dev, mut callback) = Device::build(48_000, 2, gates.clone(), 0);
        for n in 1..=2400 {
            assert!(dev.port(VOICE).send([0.; 2], n * 2 / 3));
        }
        for i in 0..5u64 {
            gates.mute(i == 1);
            gates.master(if i == 3 { 0 } else { 1000 });
            callback.write(
                &mut [0f32; 960],
                2,
                i * 10_000_000,
                Some(80_000_000 + i * 10_000_000),
            );
        }
        gates.mute(true);
        dev.poll(78_000_000).unwrap();
        assert!(!dev.port(VOICE).audible(0, 100));
        dev.poll(130_000_000).unwrap();
        for i in 0..5u64 {
            assert_eq!(dev.port(VOICE).audible(i * 320, (i + 1) * 320), i % 2 == 0);
        }
        assert!(!dev.port(VOICE).audible(310, 650));
        gates.cut(VOICE);
        assert!(!dev.port(VOICE).audible(0, 100));
    }
    #[test]
    fn only_relative_device_instants_are_used() {
        let mut c = Calibration::default();
        assert_eq!(
            c.predict(10, 9_000_000_000, 9_020_000_000),
            Some(20_000_010)
        );
        assert!(c.predict(SECOND, 9_000_000_000, 9_020_000_000).is_none());
    }

    #[test]
    fn one_callback_splits_the_utterance_break_new_rate_and_trailing_padding() {
        let gates = Gates::new();
        let (mut dev, mut cb) = Device::build(48_000, 2, gates.clone(), 0);
        let voice = dev.port(VOICE);
        for _ in 0..240 {
            assert!(voice.send([0.; 2], 0));
        }
        voice.begin_span();
        for n in 1..=240 {
            assert!(voice.send([0.; 2], n * 2 / 3));
        }
        voice.begin_span();
        for n in 1..=240 {
            assert!(voice.send([0.; 2], 160 + n * 4 / 3));
        }
        // Twenty milliseconds. Only the middle ten have source time.
        cb.write(&mut [0f32; 1920], 2, 0, Some(30_000_000));
        dev.poll(1).unwrap();
        assert_eq!(dev.port(VOICE).projected(37_500_000), 80);
        assert_eq!(dev.port(VOICE).projected(42_500_000), 320);
        assert_eq!(dev.port(VOICE).projected(90_000_000), 480);
        assert_eq!(dev.port(VOICE).position(), 0);
        for (us, expected) in [
            (34_999, 0),
            (35_000, 0),
            (37_500, 80),
            (40_000, 160),
            (42_500, 320),
            (45_000, 480),
            (55_000, 480),
        ] {
            dev.poll(us * 1000).unwrap();
            assert_eq!(dev.port(VOICE).position(), expected, "at {us} us");
        }
        assert_eq!(dev.port(VOICE).end_ns(), 45_000_000);
    }
    #[test]
    fn return_tails_do_not_move_the_voice_clock_or_survive_mute() {
        let gates = Gates::new();
        let (mut dev, mut cb) = Device::build(48_000, 2, gates.clone(), 0);
        gates.set_effect(Preset::Dreamy);
        let mut out = [0f32; 960];
        for i in 1..=480 {
            dev.port(VOICE)
                .send(if i == 478 { [0.3; 2] } else { [0.; 2] }, i);
        }
        cb.write(&mut out, 2, 0, Some(10_000_000));
        assert!(gates.ringing());
        let mut heard_tail = false;
        for i in 1..=30 {
            let now = i * 10_000_000;
            cb.write(&mut out, 2, now, Some(now + 10_000_000));
            dev.poll(now).unwrap();
            heard_tail |= out.iter().any(|x| x.abs() > 0.00001);
            assert_eq!(dev.port(VOICE).end_ns(), 20_000_000);
        }
        assert!(heard_tail);
        assert_eq!(dev.port(VOICE).position(), 480);
        gates.mute(true);
        cb.write(&mut out, 2, 310_000_000, Some(320_000_000));
        assert!(!gates.ringing());
        gates.mute(false);
        cb.write(&mut out, 2, 320_000_000, Some(330_000_000));
        assert!(out.iter().all(|x| *x == 0.));
    }
    #[test]
    fn stuck_driver_init_cannot_leave_a_line_waiting_or_spawn_a_retry_storm() {
        let mut out = Output::new(Gates::new(), Instant::now());
        let (driver, opened) = mpsc::sync_channel(1);
        out.connecting = Some((10, opened));
        out.poll(5 * SECOND, true).unwrap();
        assert!(out.poll(6 * SECOND, true).is_err());
        assert!(out.poll(9 * SECOND, true).is_err());
        assert!(out.poll(9 * SECOND, false).is_ok());
        drop(driver);
        assert!(out.poll(10 * SECOND, true).is_err());
        assert!(!out.running());
    }
    #[test]
    fn simulated_clock_stays_near_the_expected_sample_over_two_minutes() {
        // Drive the production callback with a separate, drifting clock,
        // varying buffer sizes, and 0..0.4 ms of callback scheduling noise.
        // This is a mechanical error budget, never acoustic evidence.
        for rate in [44_100, 48_000] {
            let (mut dev, mut cb) = Device::build(rate, 2, Gates::new(), 0);
            let mut out = [0f32; 2048];
            let mut n = 0;
            let mut errors: [Vec<i64>; 2] = Default::default();
            for i in 0_u64.. {
                let t = nanos(n, rate);
                if t >= 120 * SECOND {
                    break;
                }
                let frames = [96, 256, 480, 512, 880, 1024][i as usize % 6];
                let offset = 5_000 * SECOND;
                let cb_ns = t + offset + t / 10_000;
                let delay = 21_000_000;
                let now = t + (i * 35_587) % 400_000;
                let prediction = cb
                    .clock
                    .predict(now, cb_ns as u128, (cb_ns + delay) as u128);
                let port = dev.port(VOICE);
                for j in 1..=frames {
                    assert!(port.send([0.; 2], (n + j) * 32_000 / rate as u64));
                }
                cb.write(&mut out[..frames as usize * 2], 2, now, prediction);
                dev.poll(now).unwrap();
                if now > delay {
                    let at = nanos(dev.port(VOICE).position(), 32_000);
                    errors[(t / (60 * SECOND)) as usize].push(at as i64 - (now - delay) as i64);
                }
                n += frames;
            }
            let mut medians = [0; 2];
            for (index, e) in errors.iter_mut().enumerate() {
                e.sort_unstable();
                medians[index] = e[e.len() / 2];
                e.sort_unstable_by_key(|x| x.abs());
                let p95 = e[e.len() * 95 / 100].abs();
                eprintln!(
                    "{rate} Hz minute {} simulated source clock p95 absolute {p95} ns, median {} ns",
                    index + 1,
                    medians[index]
                );
                assert!(p95 < 1_500_000);
            }
            assert!((medians[1] - medians[0]).abs() < 200_000);
        }
    }
}

#[cfg(test)]
mod clock_tests;
#[cfg(test)]
mod fade_tests;
