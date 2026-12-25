//! Callback-side state. No allocation, blocking or logging in render.
//! The fake device and real adapters supply device-rate mono samples.
//! A source step describes the original frames represented by each sample.
use crate::lane::Clip;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const SECOND: u64 = 1_000_000_000;
pub fn nanos(frames: u64, hz: u32) -> u64 {
    (frames as u128 * SECOND as u128 / hz as u128) as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub clip: Clip,
    pub source: [u64; 2],
    pub output: [u64; 2],
    pub predicted_ns: u64,
    pub rate: u32,
    pub gap_frames: u32,
}
impl Span {
    pub fn end_ns(self) -> u64 {
        self.predicted_ns + nanos(self.output[1] - self.output[0], self.rate)
    }
    pub fn position(self, at: u64) -> u64 {
        let duration = self.end_ns() - self.predicted_ns;
        if duration == 0 || at >= self.end_ns() {
            return self.source[1];
        }
        self.source[0]
            + ((self.source[1] - self.source[0]) as u128
                * at.saturating_sub(self.predicted_ns) as u128
                / duration as u128) as u64
    }
}

#[derive(Default)]
pub struct Presentation {
    spans: VecDeque<Span>,
}
impl Presentation {
    /// Drop only spans that the output device should already have passed.
    /// A false return invalidates timing and must cancel dependent effects.
    pub fn push(&mut self, span: Span, now: u64) -> bool {
        if let Some(last) = self.spans.back()
            && (last.output[1] > span.output[0] || last.end_ns() > span.predicted_ns)
        {
            return false;
        }
        while self.spans.len() > 1 && self.spans[1].predicted_ns <= now {
            self.spans.pop_front();
        }
        if self.spans.len() >= 512 {
            return false;
        }
        self.spans.push_back(span);
        true
    }
    pub fn at(&self, at: u64) -> Option<(Clip, u64)> {
        let s = self.spans.iter().rev().find(|s| s.predicted_ns <= at)?;
        Some((s.clip, s.position(at)))
    }
    pub fn reset(&mut self) {
        self.spans.clear()
    }
}

pub struct Speech {
    pub clip: Clip,
    source_rate: u32,
    source: u64,
    remainder: u64,
}
impl Speech {
    pub fn new(clip: Clip, source_rate: u32) -> Self {
        assert!(source_rate > 0);
        Self {
            clip,
            source_rate,
            source: 0,
            remainder: 0,
        }
    }
}

#[derive(Default)]
pub struct Pair {
    phase: [f64; 2],
    hz: [f64; 2],
    target: [f64; 2],
    gain: f64,
    level: f64,
    remaining: u32,
}
impl Pair {
    /// Revoke by clearing the pair. For an ordinary stop, ramp to zero.
    pub fn tune(&mut self, hz: [f64; 2], level: f64, frames: u32, rate: u32) -> bool {
        if !hz.iter().all(|f| *f > 0. && *f < rate as f64 * 0.5) || !(0.0..=1.0).contains(&level) {
            return false;
        }
        if self.gain == 0. {
            self.hz = hz
        }
        self.target = hz;
        self.level = level;
        self.remaining = frames.max(1);
        true
    }
    pub fn fade(&mut self, frames: u32) {
        self.level = 0.;
        self.remaining = frames.max(1);
    }
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    pub fn active(&self) -> bool {
        self.gain > 0. || self.remaining > 0
    }
    pub fn mix(&mut self, frame: &mut [f32; 2], rate: u32) {
        if !self.active() {
            return;
        }
        if self.remaining > 0 {
            let n = self.remaining as f64;
            self.gain += (self.level - self.gain) / n;
            for i in 0..2 {
                self.hz[i] += (self.target[i] - self.hz[i]) / n;
            }
            self.remaining -= 1;
        }
        self.coast(frame, rate);
    }
    /// Continue the carrier during a pause fade without advancing a
    /// pending retune or normal stop. The caller owns the pause gain.
    pub fn coast(&mut self, frame: &mut [f32; 2], rate: u32) {
        for (i, out) in frame.iter_mut().enumerate() {
            *out += (self.gain * (self.phase[i] * std::f64::consts::TAU).sin()) as f32;
            self.phase[i] = (self.phase[i] + self.hz[i] / rate as f64).fract();
        }
    }
}

/// Stereo-linked sample peak protection. Below the knee the dry mix is
/// unchanged. Above it the gain rolls off smoothly toward a ceiling
/// about 1 dB below full scale. No lookahead or extra device frames.
pub struct PeakLimiter {
    gain: f32,
    hold_frames: u32,
    hold: u32,
    step: f32,
}
impl PeakLimiter {
    pub fn new(rate: u32) -> Self {
        Self {
            gain: 1.,
            hold_frames: rate / 100,
            hold: 0,
            step: 10. / rate.max(1) as f32,
        }
    }
    pub fn process(&mut self, mix: [f32; 2]) -> [f32; 2] {
        const KNEE: f32 = 0.75;
        const ROOM: f32 = 0.89 - KNEE;
        if !mix[0].is_finite() || !mix[1].is_finite() {
            return [0.; 2];
        }
        let peak = mix[0].abs().max(mix[1].abs());
        let limit = if peak <= KNEE {
            1.
        } else {
            let over = peak - KNEE;
            (KNEE + ROOM * (over / (over + ROOM))) / peak
        };
        // Catch an onset on the same sample. Hold for 10 ms across
        // cycles and release over at most 100 ms instead of following
        // individual zero crossings or varying the balance between ears.
        if limit < 1. && limit <= self.gain {
            self.gain = limit;
            self.hold = self.hold_frames;
        } else if self.hold != 0 {
            self.hold -= 1;
        } else {
            self.gain = (self.gain + self.step).min(limit);
        }
        mix.map(|sample| sample * self.gain)
    }
}

pub struct Mixer {
    rate: u32,
    limiter: PeakLimiter,
    output: u64,
    pub pair: Pair,
    pub paused: bool,
    pub muted: bool,
}
impl Mixer {
    pub fn new(rate: u32) -> Self {
        assert!(rate > 0);
        Self {
            rate,
            output: 0,
            limiter: PeakLimiter::new(rate),
            pair: Pair::default(),
            paused: false,
            muted: false,
        }
    }
    /// Worker owns tempo conversion. Changes take effect at span boundaries.
    /// The tail beyond supplied PCM is a gap even while another bus is active.
    pub fn render(
        &mut self,
        out: &mut [[f32; 2]],
        predicted_ns: u64,
        speech: Option<(&mut Speech, &[f32], u32)>,
    ) -> Option<Span> {
        out.fill([0.; 2]);
        if self.paused {
            self.output += out.len() as u64;
            return None;
        }
        let span = speech.map(|(track, pcm, tempo_milli)| {
            let n = pcm.len().min(out.len());
            for (frame, sample) in out.iter_mut().zip(pcm) {
                if !self.muted {
                    *frame = [*sample; 2];
                }
            }
            let before = track.source;
            let units = track.remainder + n as u64 * track.source_rate as u64 * tempo_milli as u64;
            let divisor = self.rate as u64 * 1000;
            track.source += units / divisor;
            track.remainder = units % divisor;
            Span {
                clip: track.clip,
                source: [before, track.source],
                output: [self.output, self.output + n as u64],
                predicted_ns,
                rate: self.rate,
                gap_frames: (out.len() - n) as u32,
            }
        });
        self.output += out.len() as u64;
        for frame in out {
            self.pair.mix(frame, self.rate);
            *frame = self.limiter.process(*frame);
        }
        span
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// Character onsets in logical grapheme order, normalized to this
    /// word's span. None means the spelling or timestamps were ambiguous.
    pub onsets: Option<std::sync::Arc<[u16]>>,
    pub start: u64,
    pub end: u64,
    pub range: std::ops::Range<usize>,
    pub estimated: bool,
}

/// Accepted UTF-8 byte ranges are immutable. Keep incomplete streaming tails
/// upstream until their spelling is stable. Missing timing leaves a gap.
#[derive(Default)]
pub struct Captions {
    words: Vec<Word>,
}
impl Captions {
    pub fn words(&self) -> &[Word] {
        &self.words
    }
    pub fn append(&mut self, text: &str, word: Word) -> bool {
        if word.start >= word.end
            || word.range.is_empty()
            || text.get(word.range.clone()).is_none()
            || self
                .words
                .last()
                .is_some_and(|w| w.start > word.start || w.range.end > word.range.start)
        {
            return false;
        }
        self.words.push(word);
        true
    }
    pub fn cue(&self, source: u64) -> Option<&Word> {
        let index = self
            .words
            .partition_point(|w| w.start <= source)
            .checked_sub(1)?;
        let word = &self.words[index];
        (source < word.end).then_some(word)
    }
}
