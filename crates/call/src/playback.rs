//! Monotonic controller clock. Only presentation reports advance voiced
//! words. Synthetic captions use H's incremental 210 WPM approximation.
use crate::{
    audio::{SECOND, Word},
    captions::{Pronunciation, phrases},
    chat::{Response, Stream},
    lane::{Action, Batch, Clip, Failure},
    speech::{Alignment, Detector, RATE, Utterance},
    store::{Attempt, Delivery, DraftInput, Error, Id, Mode, Progress, Result, Store},
};
use std::collections::VecDeque;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct Synthesis {
    pub provider: String,
    pub model: String,
    pub voice: String,
    pub parameters: serde_json::Value,
    pub transformed: String,
    pub continuity: serde_json::Value,
}
impl Synthesis {
    pub(crate) fn identity(&self) -> Result<String> {
        if [&self.provider, &self.model, &self.voice, &self.transformed]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return Err(Error::Invalid("incomplete speech cache identity"));
        }
        serde_json::to_string(self).map_err(|_| Error::Invalid("invalid speech inputs"))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Recording {
    pub pcm: Vec<u8>,
    pub alignment: Vec<Alignment>,
}
impl Recording {
    pub fn frames(&self) -> u64 {
        self.pcm.len() as u64 / 2
    }
    pub fn validate(&self) -> Result<()> {
        if self.pcm.is_empty()
            || !self.pcm.len().is_multiple_of(2)
            || self.frames() > RATE as u64 * 180
            || self.alignment.iter().any(|a| {
                a.character_start_times_seconds
                    .iter()
                    .chain(&a.character_end_times_seconds)
                    .any(|t| !t.is_finite())
            })
        {
            return Err(Error::Invalid("invalid speech recording"));
        }
        Ok(())
    }
    fn cues(&self, text: &str) -> Result<Vec<Word>> {
        self.validate()?;
        Ok(Pronunciation::default()
            .apply(text)
            .align(&self.alignment, self.frames(), true))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub clip: Clip,
    pub index: usize,
}
mod chunks;
use chunks::split_long;

struct Voice {
    chunks: Vec<Utterance>,
    resets: Vec<usize>,
    index: usize,
    frames: u64,
    at: u64,
    // A new device may need to play a sentence twice. Keep the original
    // alignment locked, and the last visible cue until new audio arrives.
    locked_through: u64,
    held_cue: Option<Cue>,
    cues: Vec<Word>,
    joined: Option<(u64, Vec<Word>)>,
    carry: Option<Cue>,
    sealed: bool,
    phrase: Option<std::ops::Range<usize>>,
    unmuted_from: u64,
}
impl Voice {
    /// Keep the original synthesis boundaries only for an unchanged
    /// structured reply. An edited reply always uses its current text.
    fn replay(lines: Vec<String>, text: &str) -> Self {
        if lines.len() < 2 || lines.join("\n\n") != text {
            return Self::new(text);
        }
        let mut v = Self::new("");
        v.resets.clear();
        let mut offset = 0;
        for line in lines {
            v.resets.push(v.chunks.len());
            for mut chunk in Self::new(&line).chunks {
                chunk.raw.start += offset;
                chunk.raw.end += offset;
                v.chunks.push(chunk);
            }
            offset += line.len() + 2;
        }
        v
    }
    fn new(text: &str) -> Self {
        let mut detector = Detector::default();
        let mut chunks = detector.feed(text);
        chunks.extend(detector.finish());
        let chunks = chunks
            .into_iter()
            .flat_map(|u| split_long(u, text))
            .collect();
        Self {
            chunks,
            resets: vec![0],
            index: 0,
            frames: 0,
            at: 0,
            locked_through: 0,
            held_cue: None,
            cues: vec![],
            joined: None,
            carry: None,
            sealed: false,
            phrase: None,
            unmuted_from: 0,
        }
    }
}

/// Use the playback plan for cache checks too. Stop at the first
/// miss and reset text continuity at each original speech step.
pub(crate) fn check_replay(
    text: &str,
    lines: Vec<String>,
    mut hit: impl FnMut(&str, bool) -> Result<bool>,
) -> Result<bool> {
    let mut plan = Voice::replay(lines, text);
    plan.reuse_recordings(text, |line| hit(line, false))?;
    if plan.chunks.is_empty() {
        return Ok(false);
    }
    for (i, chunk) in plan.chunks.iter().enumerate() {
        if !hit(&chunk.spoken, plan.resets.binary_search(&i).is_err())? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cue {
    /// Locked source interval in this recording. Holds between recordings
    /// and synthetic clocks have no current PCM interval.
    pub source: Option<(u64, u64)>,
    pub duration: f32,
    /// Source-clock seconds. A gap advances while genuinely silent samples
    /// play, but never while playback is paused or waiting for more data.
    pub elapsed: f32,
    pub past_end: f32,
    pub onsets: Option<std::sync::Arc<[u16]>>,
    /// Only revealed words. Keep upcoming words private until their onset.
    pub text: String,
    pub accent_from: usize,
    pub fraction: f32,
    pub estimated: bool,
    /// Revealed byte range within this step. Stable across identical words.
    pub at: usize,
}
impl Cue {
    /// Advance a display copy of the current word over submitted source
    /// samples. This can neither reveal a new word nor confirm delivery.
    pub fn advance_samples(&mut self, frames: u64) {
        if frames == 0 || self.duration <= 0. {
            return;
        }
        self.elapsed += frames as f32 / RATE as f32;
        self.past_end = (self.elapsed - self.duration).max(0.);
        self.fraction = (self.elapsed / self.duration).min(1.);
    }
}
/// Use one grouping and reveal rule for synthesized and silent speech.
/// Once any member has appeared we keep the group, even if more timing
/// arrives. Only a few words of lookahead are needed to decide the group.
fn locate(
    phrase: &mut Option<std::ops::Range<usize>>,
    text: &str,
    words: &[Word],
    i: usize,
    second: u64,
) {
    if phrase.as_ref().is_some_and(|p| p.contains(&i)) {
        return;
    }
    let mut from = phrase.as_ref().map_or(0, |p| p.end.min(i));
    while from <= i {
        let end = (from + 8).min(words.len());
        let Some(next) = phrases(text, &words[from..end], second * 420 / 1000, |_| true)
            .into_iter()
            .next()
        else {
            *phrase = None;
            return;
        };
        *phrase = Some(from..from + next.end);
        from += next.end;
    }
}
fn reveal(
    text: &str,
    words: &[Word],
    phrase: &Option<std::ops::Range<usize>>,
    i: usize,
    at: u64,
    offset: usize,
    second: u64,
) -> Option<Cue> {
    let phrase = phrase.as_ref().filter(|p| p.contains(&i))?;
    let mut cue = String::new();
    let mut from = 0;
    let mut previous = None;
    for w in words.get(phrase.start..=i)? {
        if let Some(end) = previous
            && w.range.start != end
        {
            cue.push(' ')
        }
        from = cue.len();
        cue.push_str(text.get(w.range.clone())?);
        previous = Some(w.range.end)
    }
    let w = &words[i];
    Some(Cue {
        source: (second == RATE as u64).then_some((w.start, w.end)),
        duration: (w.end - w.start) as f32 / second as f32,
        onsets: w.onsets.clone(),
        elapsed: at.saturating_sub(w.start) as f32 / second as f32,
        past_end: at.saturating_sub(w.end) as f32 / second as f32,
        text: cue,
        accent_from: from,
        at: offset + w.range.start,
        fraction: (at.saturating_sub(w.start) as f32 / (w.end - w.start) as f32).min(1.),
        estimated: w.estimated,
    })
}
impl Voice {
    fn sentence_start(&self) -> u64 {
        if self.held_cue.is_some() {
            return self.at;
        }
        let text = &self.chunks[self.index].spoken;
        // Use the recording's mapped words, including pronunciation
        // substitutions. A finished sentence followed by a silent gap
        // can continue in that gap without repeating the previous words.
        for pair in self.cues.windows(2).rev() {
            let (left, right) = (&pair[0], &pair[1]);
            if left.end > self.at && right.start >= self.at {
                continue;
            }
            if text[left.range.end..right.range.start].contains("\n\n")
                || text[left.range.clone()]
                    .trim_end_matches(['"', '\'', '”', '’', ')', '」', '』'])
                    .ends_with(['.', '!', '?', '…', '。', '！', '？'])
            {
                return right.start.min(self.at);
            }
        }
        0
    }
    fn cue(&self) -> Option<Cue> {
        self.project(self.at)
    }
    /// The first word after a request boundary can be in the same
    /// output buffer as the previous word. Only project into a sealed
    /// continuation on that very same device clock and speech step.
    fn next_frame(&self, frame: u64) -> Option<u64> {
        let next = |words: &[Word], start, frames| {
            let i = words.partition_point(|w| w.start < start);
            let through = words.get(i)?.start.checked_add(1)?;
            (through <= frames).then_some(through)
        };
        if let Some(at) = next(&self.cues, frame, self.frames) {
            return Some(at);
        }
        let (frames, words) = self.joined.as_ref()?;
        let offset = next(words, frame.saturating_sub(self.frames), *frames)?;
        Some(self.frames + offset)
    }
    fn project(&self, frame: u64) -> Option<Cue> {
        if frame <= self.at
            && let Some(cue) = &self.held_cue
        {
            return Some(cue.clone());
        }
        if frame > self.frames
            && let Some((frames, words)) = &self.joined
        {
            let local = (frame - self.frames).min(*frames);
            let Some(i) = words.partition_point(|w| w.start < local).checked_sub(1) else {
                let mut carry = self.project(self.frames)?;
                carry.source = None;
                carry.advance_samples(local);
                return Some(carry);
            };
            let chunk = self.chunks.get(self.index + 1)?;
            let mut phrase = None;
            locate(&mut phrase, &chunk.spoken, words, i, RATE as u64);
            let mut cue = reveal(
                &chunk.spoken,
                words,
                &phrase,
                i,
                local,
                chunk.raw.start,
                RATE as u64,
            )?;
            if let Some((start, end)) = &mut cue.source {
                *start += self.frames;
                *end += self.frames;
            }
            return Some(cue);
        }
        let frame = frame.max(self.at).min(self.frames);
        let Some(i) = self
            .cues
            .partition_point(|w| w.start < frame)
            .checked_sub(1)
        else {
            // A paragraph boundary is a transport detail. Keep its last
            // cue during starvation and age it only through actual leading
            // silence in the next recording of this same speech step.
            let mut cue = self.carry.clone()?;
            cue.source = None;
            let gap = frame as f32 / RATE as f32;
            cue.elapsed += gap;
            cue.past_end += gap;
            return Some(cue);
        };
        let chunk = self.chunks.get(self.index)?;
        let mut phrase = self.phrase.clone();
        locate(&mut phrase, &chunk.spoken, &self.cues, i, RATE as u64);
        reveal(
            &chunk.spoken,
            &self.cues,
            &phrase,
            i,
            frame,
            chunk.raw.start,
            RATE as u64,
        )
    }
    fn locate_phrase(&mut self) {
        if let Some(i) = self
            .cues
            .partition_point(|w| w.start < self.at)
            .checked_sub(1)
        {
            locate(
                &mut self.phrase,
                &self.chunks[self.index].spoken,
                &self.cues,
                i,
                RATE as u64,
            )
        }
    }
}

struct Line {
    clip: Clip,
    origin: Clip,
    provisional: bool,
    failure: Option<Failure>,
    text: String,
    voice: Option<Voice>,
    clock: CaptionClock,
    progress: Progress,
    saved: Option<(u64, usize)>,
}

/// Each revealed word keeps its start time even while more text arrives.
/// Do not bank underrun time against text which has not arrived yet.
#[derive(Default)]
pub struct CaptionClock {
    source: String,
    words: Vec<Word>,
    at: u64,
    end: usize,
    phrase: Option<std::ops::Range<usize>>,
    last: Option<u64>,
}
impl CaptionClock {
    pub fn shown<'a>(&self, text: &'a str) -> &'a str {
        text.get(..self.end).unwrap_or_default()
    }
    fn current(&self) -> Option<usize> {
        self.words
            .partition_point(|w| w.start <= self.at)
            .checked_sub(1)
    }
    pub fn cue(&self, text: &str) -> Option<Cue> {
        self.project(text, 0)
    }
    pub fn project(&self, text: &str, ahead: u64) -> Option<Cue> {
        let time = self.at.saturating_add(ahead);
        let i = self
            .words
            .partition_point(|w| w.start <= time)
            .checked_sub(1)?;
        let mut phrase = self.phrase.clone();
        locate(&mut phrase, text, &self.words, i, SECOND);
        reveal(text, &self.words, &phrase, i, time, 0, SECOND)
    }
    /// Earliest onset strictly after this projection, measured in ns
    /// from this tick. Silent captions have no source sample clock.
    pub fn next_onset(&self, ahead: u64) -> Option<u64> {
        let time = self.at.saturating_add(ahead);
        let index = self.words.partition_point(|w| w.start <= time);
        Some(self.words.get(index)?.start.saturating_sub(self.at))
    }
    pub fn hold(&mut self, now: u64) {
        self.last = Some(now);
    }
    fn extend(&mut self, text: &str) {
        if self.source == text {
            return;
        }
        if !text.starts_with(&self.source) {
            *self = Self::default();
        }
        // The last grapheme or word may have grown. Re-scan only this
        // suffix so "hel" + "lo" continues the cue that already entered.
        let start = self.words.pop().map_or(0, |w| w.range.start);
        let mut previous = self.words.last().map_or(0, |w| w.range.end);
        let mut at = self.words.last().map_or(0, |w| w.end);
        for token in crate::captions::tokens(&text[start..]) {
            let range = start + token.start..start + token.end;
            let blanks = text[previous..range.start]
                .chars()
                .filter(|c| c.is_whitespace())
                .count();
            if previous > 0 {
                at += blanks as u64 * SECOND / 20;
            }
            let end = at + text[range.clone()].graphemes(true).count() as u64 * SECOND * 2 / 35;
            previous = range.end;
            self.words.push(Word {
                onsets: None,
                range,
                start: at,
                end,
                estimated: true,
            });
            at = end;
        }
        self.source.push_str(&text[self.source.len()..]);
    }
    fn resume(text: &str, displayed: usize, prior: Option<Cue>, now: u64) -> Self {
        let mut clock = Self::default();
        if displayed == 0 {
            return clock;
        }
        clock.extend(text);
        clock.hold(now);
        clock.end = displayed;
        let k = clock.words.partition_point(|w| w.range.end <= displayed);
        if let Some(i) = k.checked_sub(1) {
            let w = &clock.words[i];
            let prior = prior.filter(|c| c.at == w.range.start);
            let fraction = prior.as_ref().map_or(1., |c| c.fraction);
            clock.at = w.start + ((w.end - w.start) as f64 * fraction as f64).round() as u64;
            let mut from = i;
            if let Some(c) = prior {
                clock.words[i].onsets = c.onsets;
                // Stop TTS should keep the entered phrase and its sweep.
                if c.accent_from > 0 {
                    for first in (i.saturating_sub(4)..i).rev() {
                        if reveal(
                            text,
                            &clock.words,
                            &Some(first..i + 1),
                            i,
                            clock.at,
                            0,
                            SECOND,
                        )
                        .is_some_and(|other| other.text == c.text)
                        {
                            from = first;
                            break;
                        }
                    }
                }
            }
            clock.phrase = Some(from..i + 1);
        }
        clock
    }
    pub fn advance(&mut self, text: &str, now: u64) -> bool {
        let known = self.words.last().map_or(0, |w| w.end);
        self.extend(text);
        let delta = now.saturating_sub(self.last.replace(now).unwrap_or(now));
        self.at = self.at.saturating_add(delta).min(known);
        if let Some(i) = self.current() {
            self.end = self.words[i].range.end;
            locate(&mut self.phrase, text, &self.words, i, SECOND);
        }
        let done = self.words.last().is_none_or(|w| self.at >= w.end);
        if done && !self.words.is_empty() {
            self.end = text.len();
        }
        done
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMode {
    /// Use the current voice or captions preference. The caller has
    /// authorized synthesis on a cache miss when voice is enabled.
    Normal,
    /// Load this exact playback from disk only. The restriction travels
    /// with the ticket, including across Skip, requeue and other work.
    CacheOnly,
}
#[derive(Clone, Copy)]
struct Replay {
    id: Id,
    clip: Clip,
    mode: ReplayMode,
}

/// One queue for live batches and historical messages. Playback never owns
/// an audio device or calls a synthesizer. Workers must echo the exact Piece.
pub struct Playback {
    lane: Delivery,
    line: Option<Line>,
    adjacent: Option<(Clip, Voice)>,
    history: VecDeque<Replay>,
    voice: bool,
    replay_voice: bool,
    muted: bool,
    silent_turn: Option<u64>,
    detecting: Option<(Id, Detector)>,
    probe_after: usize,
    checkpoint_error: Option<Error>,
}
impl Playback {
    pub fn new(session: u64, voice: bool) -> Self {
        Self {
            lane: Delivery::new(session),
            line: None,
            adjacent: None,
            history: VecDeque::new(),
            voice,
            replay_voice: voice,
            muted: false,
            silent_turn: None,
            detecting: None,
            probe_after: 0,
            checkpoint_error: None,
        }
    }
    pub fn activate(&mut self, owner: u64) {
        self.lane.activate(owner)
    }
    pub fn revoke(&mut self, db: &mut Store, owner: u64) -> Result<()> {
        self.lane.revoke(db, owner)?;
        self.prune();
        Ok(())
    }
    pub fn withdraw(&mut self, db: &mut Store, actions: &[u64]) -> Result<()> {
        self.lane.withdraw(db, actions)?;
        self.prune();
        Ok(())
    }
    pub fn paused(&self) -> bool {
        self.lane.paused()
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn active(&self, batch: Batch) -> bool {
        self.lane.active(batch)
    }
    /// Check the external deadline even while a failed save delays the
    /// next lane tick. A local executor can still withdraw an unclaimed job.
    pub fn can_claim(&self, action: Action, now: u64) -> bool {
        self.lane.can_claim(action, now)
    }
    pub fn record_withdrawal(&mut self, db: &mut Store, action: Action) -> Result<()> {
        self.lane.record_withdrawal(db, action)
    }
    pub fn idle(&self) -> bool {
        self.lane.idle()
    }
    pub fn provisional(&self) -> bool {
        self.line.as_ref().is_some_and(|l| l.provisional)
    }
    pub fn discard_preview(&mut self) {
        self.detecting = None;
        if self.provisional() {
            self.line = None;
        }
    }
    /// Plain streamed dialogue can start voicing at its first stable
    /// paragraph. A partially received tool call never enters this path.
    /// Keep the original job ID when the terminal reserves a real lane.
    pub fn preview_text(&mut self, a: &Attempt, stream: &Stream) -> Result<()> {
        if !self.lane.idle()
            || !stream.fragments().is_empty()
            || (!self.provisional() && !self.voice_enabled(a.turn))
        {
            return Ok(());
        }
        let full = stream.partial();
        if full.is_empty() {
            return Ok(());
        }
        // When voice was cut during streaming, keep the silent caption
        // clock moving even if no further paragraph arrives.
        if let Some(l) = &mut self.line
            && l.provisional
            && l.voice.is_none()
        {
            l.text = crate::speech::sanitize(full);
            return Ok(());
        }
        if self
            .detecting
            .as_ref()
            .is_none_or(|(request, _)| *request != a.request)
        {
            self.detecting = Some((a.request, Detector::default()));
            self.probe_after = 128;
        }
        let detector = &mut self.detecting.as_mut().unwrap().1;
        let new = full
            .get(detector.buffered().len()..)
            .ok_or(Error::Invalid("Streamed paragraph changed"))?;
        let ready = detector.feed(new);
        let (text, plan) = if let Some(last) = ready.last() {
            let text = crate::speech::sanitize(&full[..last.raw.end]);
            let plan = Voice::new(&text);
            (text, plan)
        } else if self.line.is_none() && full.len() >= self.probe_after && full.len() <= 32 * 1024 {
            // A monologue without blank lines can start at a stable
            // interior sentence. Probe only the opening, at bounded
            // intervals, and never send the still-growing tail.
            self.probe_after = full.len() + 64;
            let mut live = crate::speech::LiveText::default();
            live.update(full, false);
            let mut plan = Voice::new(live.text());
            if plan.chunks.len() < 2 {
                return Ok(());
            }
            plan.chunks.truncate(1);
            (live.text()[..plan.chunks[0].raw.end].to_owned(), plan)
        } else {
            return Ok(());
        };
        let clip = Clip {
            batch: Batch {
                session: 0,
                sequence: a.request as u64,
                turn: a.turn as u64,
            },
            index: 0,
        };
        if let Some(l) = &mut self.line {
            if l.origin != clip {
                return Err(Error::Invalid("Stale voice preview"));
            }
            if let Some(v) = &mut l.voice
                && plan.chunks.starts_with(&v.chunks)
            {
                v.chunks = plan.chunks;
            }
            l.text = text;
        } else if !plan.chunks.is_empty() {
            self.line = Some(Line {
                clip,
                origin: clip,
                provisional: true,
                failure: None,
                text,
                voice: Some(plan),
                clock: Default::default(),
                progress: Default::default(),
                saved: None,
            });
        }
        Ok(())
    }
    /// The desktop can spend longer than fifteen minutes presenting a
    /// healthy reply or a queue of earlier replays. Only actual progress
    /// on the speech lane renews this watchdog. Endpoint and tool timeouts
    /// remain independent. Use accept for a fixed absolute deadline.
    pub fn accept_live(
        &mut self,
        db: &mut Store,
        attempt: &Attempt,
        mut response: impl std::borrow::BorrowMut<Response>,
        mode: Mode,
        now: u64,
    ) -> Result<Option<Batch>> {
        const IDLE: u64 = 900 * SECOND;
        let batch = self.admit(
            db,
            attempt,
            response.borrow_mut(),
            mode,
            now.saturating_add(IDLE),
        )?;
        if let Some(batch) = batch {
            self.lane.watch_progress(batch, IDLE);
        }
        Ok(batch)
    }
    pub fn accept(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        mut r: Response,
        mode: Mode,
        deadline: u64,
    ) -> Result<Option<Batch>> {
        self.admit(db, a, &mut r, mode, deadline)
    }
    fn admit(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        r: &mut Response,
        mode: Mode,
        deadline: u64,
    ) -> Result<Option<Batch>> {
        self.detecting = None;
        if matches!(mode, Mode::Deferred { speech: false }) {
            self.silent_turn = Some(a.turn as u64);
        }
        let failed = self
            .line
            .as_ref()
            .filter(|l| l.provisional)
            .and_then(|l| l.failure);
        let batch = self.lane.admit(db, a, r, mode, deadline, failed)?;
        if self.provisional() {
            if let Some((clip, text)) = self
                .lane
                .current_line()
                .filter(|(clip, _)| Some(clip.batch) == batch)
            {
                let line = self.line.as_mut().unwrap();
                if let Some(v) = &mut line.voice {
                    let final_steps = Voice::new(text).chunks;
                    if !final_steps.starts_with(&v.chunks) {
                        self.line = None;
                        self.lane.omit(db, clip, Failure::Speech)?;
                        return Err(Error::Invalid("Streamed text changed before completion"));
                    }
                    v.chunks = final_steps;
                }
                line.text = text.into();
                line.clip = clip;
                line.provisional = false;
            } else {
                self.line = None;
            }
        }
        Ok(batch)
    }
    pub fn pause(&mut self, db: &mut Store, now: u64, held: bool) -> Result<()> {
        let advance = if held && !self.paused() {
            self.tick(db, now)
        } else {
            Ok(())
        };
        let hold = self.lane.pause(db, held, now);
        if let Some(l) = &mut self.line {
            l.clock.hold(now);
        }
        advance.and(hold)
    }
    pub fn mute(&mut self, mute: bool) {
        if mute != self.muted
            && let Some(l) = &mut self.line
            && let Some(v) = &mut l.voice
        {
            v.unmuted_from = v.at;
            l.progress.partial_word = None;
        }
        self.muted = mute;
    }
    pub fn note_speech_cut(&mut self, piece: Piece, cut: crate::store::SpeechCut) {
        if piece.clip.batch.turn != 0
            && self.piece() == Some(piece)
            && let Some(line) = &mut self.line
        {
            line.progress.speech_cut.get_or_insert(cut);
            line.saved = None;
        }
    }
    pub fn stop_tts(&mut self, turn: Id, now: u64) {
        self.silent_turn = Some(turn as u64);
        self.adjacent = None;
        if let Some(l) = &mut self.line
            && l.clip.batch.turn == turn as u64
            && let Some(voice) = l.voice.take()
        {
            if l.provisional
                && let Some((_, detector)) = self.detecting.take()
            {
                // The stable voiced prefix may exclude the unfinished paragraph.
                l.text = crate::speech::sanitize(detector.buffered());
            }
            // During a repeated sentence the transcript can be ahead
            // of the active word. Keep that prefix and resume the silent
            // clock at the word that was actually being repeated.
            let prior = voice.cue();
            let mut displayed = l.progress.displayed.len();
            if voice.at < voice.locked_through
                && let Some(cue) = &prior
            {
                displayed = displayed.min(cue.at + cue.text[cue.accent_from..].len());
            }
            l.clock = CaptionClock::resume(&l.text, displayed, prior, now);
        }
    }
    /// Change defaults only when the current call has drained. Autoplay
    /// can be off and still allow the user to request a voiced replay.
    pub fn configure(&mut self, voice: bool, replay_voice: bool) -> Result<()> {
        if !self.idle() {
            return Err(Error::Invalid("Finish playback before changing voice"));
        }
        self.voice = voice;
        self.replay_voice = replay_voice;
        Ok(())
    }
    pub fn voice_enabled(&self, turn: Id) -> bool {
        self.voice && self.silent_turn != Some(turn as u64)
    }
    pub fn cue(&self) -> Option<Cue> {
        let l = self.line.as_ref()?;
        if let Some(v) = &l.voice {
            v.cue()
        } else {
            l.clock.cue(&l.text)
        }
    }
    /// Read-only display estimate. It cannot advance progress, authorize
    /// an action, cross a clip boundary or add audio during starvation.
    pub fn project(&self, ahead: u64, source: Option<u64>) -> Option<Cue> {
        let line = self.line.as_ref()?;
        if self.paused() || ahead == 0 {
            return self.cue();
        }
        match &line.voice {
            Some(voice) => voice.project(source.unwrap_or(voice.at)),
            None => line.clock.project(&line.text, ahead),
        }
    }
    /// Read-only successor to project(). The owner can publish a single
    /// boundary already covered by its device reports. Never predict the
    /// start of a different speech step, an unavailable word or a held line.
    pub fn successor(
        &self,
        ahead: u64,
        source: Option<u64>,
        deadline: impl FnOnce(u64) -> Option<u64>,
    ) -> Option<(u64, Cue)> {
        if self.paused() {
            return None;
        }
        let line = self.line.as_ref()?;
        if let Some(voice) = &line.voice {
            let next = voice.next_frame(source?.max(voice.at))?;
            let due = deadline(next)?;
            Some((due, voice.project(next)?))
        } else {
            let due = line.clock.next_onset(ahead)?;
            if due > 30_000_000 {
                return None;
            }
            Some((due, line.clock.project(&line.text, due)?))
        }
    }
    pub fn current(&self) -> Option<Clip> {
        self.line.as_ref().map(|l| l.clip)
    }
    /// Byte extent of the current sealed speech step, in the same
    /// coordinates as Cue::at. A streaming prefix has no denominator yet.
    /// This is a reading position, never a duration or a seek target.
    pub fn passage_extent(&self) -> Option<usize> {
        let line = self.line.as_ref()?;
        (!line.provisional && !line.text.is_empty()).then_some(line.text.len())
    }
    pub fn progress(&self) -> Option<&Progress> {
        self.line.as_ref().map(|l| &l.progress)
    }
    /// A voice check uses the real queue with no message, turn or tool
    /// identity. It can be skipped and never changes conversation history.
    pub fn check_voice(&mut self, db: &mut Store) -> Result<()> {
        if !self.replay_voice || !self.idle() || self.paused() || self.line.is_some() {
            return Err(Error::Invalid(
                "Apply voice settings and finish playback first",
            ));
        }
        self.lane.audition(db, "Hello!".into())?;
        Ok(())
    }
    pub fn checking_voice(&self) -> bool {
        self.lane.current().is_some_and(|c| c.batch.turn == 0) && self.replaying().is_none()
    }
    /// Reconcile the same cached whole-line candidates as the read-only
    /// cache indicator before the first piece is loaded or prefetched.
    pub fn reuse_cached_replay(
        &mut self,
        db: &Store,
        key: impl Fn(&str) -> Synthesis,
    ) -> Result<()> {
        if self.paused() || self.replaying().is_none() {
            return Ok(());
        }
        if let Some(line) = &mut self.line
            && let Some(voice) = &mut line.voice
        {
            voice.reuse_recordings(&line.text, |spoken| db.has_speech(&key(spoken)))?;
        }
        Ok(())
    }
    pub fn replaying(&self) -> Option<Id> {
        self.history
            .front()
            .filter(|entry| Some(entry.clip) == self.lane.current())
            .map(|entry| entry.id)
    }
    pub fn replay_mode(&self, clip: Clip) -> ReplayMode {
        self.history
            .iter()
            .find(|entry| entry.clip == clip)
            .map_or(ReplayMode::Normal, |entry| entry.mode)
    }
    pub fn queued(&self) -> impl Iterator<Item = Id> + '_ {
        self.history.iter().map(|entry| entry.id)
    }
    pub fn toggle(&mut self, db: &mut Store, id: Id) -> Result<Option<Clip>> {
        self.toggle_replay(db, id, ReplayMode::Normal)
    }
    pub fn toggle_replay(
        &mut self,
        db: &mut Store,
        id: Id,
        mode: ReplayMode,
    ) -> Result<Option<Clip>> {
        if let Some(&Replay { clip, .. }) = self.history.iter().find(|entry| entry.id == id) {
            if self.lane.current() != Some(clip) {
                self.lane.omit(db, clip, Failure::Omitted)?;
                self.prune();
            }
            return Ok(None);
        }
        let clip = self.lane.replay(db, id)?;
        self.history.push_back(Replay { id, clip, mode });
        Ok(Some(clip))
    }
    pub fn skip(&mut self, db: &mut Store) -> Result<bool> {
        let Some(c) = self.lane.current().filter(|c| c.batch.turn == 0) else {
            return Ok(false);
        };
        self.lane.omit(db, c, Failure::Omitted)?;
        self.prune();
        Ok(true)
    }
    fn prune(&mut self) {
        if self
            .adjacent
            .as_ref()
            .is_some_and(|(clip, _)| !self.lane.active(clip.batch))
        {
            self.adjacent = None;
        }
        if !self.provisional() && self.current() != self.lane.current() {
            self.line = None;
        }
        self.history
            .retain(|entry| self.lane.active(entry.clip.batch));
    }
    /// Carry the provisional caption cursor into the validated first step.
    /// No invocation is admitted until accept has checked the terminal.
    pub fn adopt(&mut self, batch: Batch, clock: CaptionClock, streamed: &str) {
        if let Some((clip, text)) = self.lane.current_line()
            && clip.batch == batch
            && !self.voice_enabled(clip.batch.turn as Id)
            && clip.index == 0
            && text.starts_with(streamed)
            && self.line.is_none()
        {
            self.line = Some(Line {
                origin: clip,
                provisional: false,
                failure: None,
                clip,
                text: text.into(),
                voice: None,
                saved: None,
                progress: Progress {
                    displayed: clock.shown(text).into(),
                    ..Default::default()
                },
                clock,
            });
        }
    }
    pub fn tick(&mut self, db: &mut Store, now: u64) -> Result<()> {
        self.lane.tick(db, now)?;
        self.prune();
        if self.paused() {
            // A terminal may just have adopted a newer streaming prefix.
            self.checkpoint(db, now);
            return Ok(());
        }
        if self.line.is_none()
            && let Some((clip, text)) = self.lane.speech()
        {
            let voice = if clip.batch.turn == 0 {
                if self.checking_voice() {
                    Some(Voice::new(text))
                } else if let Some(id) = self.replaying().filter(|_| {
                    self.replay_voice || self.replay_mode(clip) == ReplayMode::CacheOnly
                }) {
                    Some(Voice::replay(db.spoken_steps(id)?, text))
                } else {
                    None
                }
            } else {
                self.voice_enabled(clip.batch.turn as Id).then(|| {
                    self.adjacent
                        .take()
                        .filter(|(next, _)| *next == clip)
                        .map_or_else(|| Voice::new(text), |(_, plan)| plan)
                })
            };
            self.line = Some(Line {
                origin: clip,
                provisional: false,
                failure: None,
                clip,
                text: text.to_owned(),
                voice,
                clock: CaptionClock::default(),
                saved: None,
                progress: Progress::default(),
            });
        }
        if self.adjacent.is_none()
            && let Some(line) = &self.line
            && !line.provisional
            && line.clip.batch.turn != 0
            && line
                .voice
                .as_ref()
                .is_some_and(|v| v.index + 1 == v.chunks.len())
            && let Some((clip, text)) = self.lane.following_speech(line.clip)
        {
            self.adjacent = Some((clip, Voice::new(text)));
        }
        if let Some(l) = &mut self.line
            && l.voice.is_none()
        {
            let before = l.clock.at;
            let done = l.clock.advance(&l.text, now);
            if l.clock.at > before {
                self.lane.progressed(l.clip);
            }
            let shown = l.clock.shown(&l.text);
            if shown.len() > l.progress.displayed.len() {
                l.progress
                    .displayed
                    .push_str(&shown[l.progress.displayed.len()..]);
            }
            if done && !l.provisional {
                self.complete(db, now)?;
            }
        }
        if self.line.as_ref().is_some_and(|l| {
            !l.provisional && l.voice.as_ref().is_some_and(|v| v.index == v.chunks.len())
        }) {
            self.complete(db, now)?;
        }
        self.checkpoint(db, now);
        Ok(())
    }
    /// Only a periodic prefix save can fail softly. Final presentation
    /// and action journals remain mandatory before releasing a dependency.
    pub fn take_warning(&mut self) -> Option<Error> {
        self.checkpoint_error.take()
    }
    fn checkpoint(&mut self, db: &mut Store, now: u64) {
        if let Some(l) = &mut self.line
            && !l.provisional
            && !l.progress.displayed.is_empty()
            && l.saved.is_none_or(|(at, n)| {
                n != l.progress.displayed.len() && now.saturating_sub(at) >= SECOND / 2
            })
        {
            let saved = match self.lane.checkpoint(db, l.clip, &l.progress) {
                Ok(()) => l.progress.displayed.len(),
                Err(error) => {
                    self.checkpoint_error = Some(error);
                    // Retry the latest prefix after the regular interval,
                    // even when the user paused on the same word.
                    l.saved.map_or(0, |(_, len)| len)
                }
            };
            l.saved = Some((now, saved));
        }
    }
    fn complete(&mut self, db: &mut Store, now: u64) -> Result<()> {
        let l = self.line.as_ref().unwrap();
        if !self.lane.present(db, l.clip, now, &l.progress)? {
            return Err(Error::Invalid("stale presentation"));
        }
        self.prune();
        Ok(())
    }
    /// Stable through pause. Cancellation invalidates this identity before
    /// new synthesis or prefetch requests are allowed.
    pub fn piece(&self) -> Option<Piece> {
        let l = self.line.as_ref()?;
        let v = l.voice.as_ref()?;
        v.chunks.get(v.index)?;
        Some(Piece {
            clip: l.origin,
            index: v.index,
        })
    }
    /// The lane can reach the prefetched step before its predecessor's
    /// presentation is saved. Keep preparation alive until tick can release
    /// this exact clip, including if delivery is paused during the retry.
    pub fn awaiting_adjacent_speech(&self) -> bool {
        self.adjacent
            .as_ref()
            .is_some_and(|(clip, _)| self.lane.current() == Some(*clip))
    }
    /// Re-prime only the interrupted recording. Keep the lane, previous
    /// receipts, displayed prefix and all authorized synthesis unchanged.
    /// The replacement device starts at the returned source frame.
    pub fn restart_sentence(&mut self, piece: Piece) -> Option<u64> {
        if self.piece() != Some(piece) {
            return None;
        }
        let v = self.line.as_mut()?.voice.as_mut()?;
        let from = v.sentence_start();
        v.held_cue = v.cue();
        v.locked_through = v.locked_through.max(v.at);
        v.joined = None;
        v.phrase = None;
        v.at = from;
        v.unmuted_from = from;
        Some(from)
    }
    pub fn contiguous(&self, piece: Piece) -> bool {
        self.line
            .as_ref()
            .filter(|l| l.origin == piece.clip)
            .and_then(|l| l.voice.as_ref())
            .is_some_and(|v| piece.index > 0 && v.resets.binary_search(&piece.index).is_err())
    }
    /// A forced split inside a long paragraph still carries text context.
    /// Only an actual paragraph break merits the user's extra silence.
    pub fn paragraph_break(&self, piece: Piece) -> bool {
        if !self.contiguous(piece) {
            return false;
        }
        let Some(l) = &self.line else { return false };
        let Some(v) = &l.voice else { return false };
        let Some(chunk) = v.chunks.get(piece.index) else {
            return false;
        };
        let end = v.chunks[piece.index - 1].raw.end;
        l.text
            .get(end..chunk.raw.start)
            .is_some_and(|gap| gap.contains("\n\n"))
    }
    /// The current utterance and at most one prefetch.
    pub fn voice_job(&self, ahead: usize) -> Option<(Piece, &str)> {
        if ahead > 1 || self.paused() {
            return None;
        }
        let l = self.line.as_ref()?;
        let v = l.voice.as_ref()?;
        let index = v.index + ahead;
        if ahead == 1 && index == v.chunks.len() && !l.provisional {
            let (clip, plan) = self.adjacent.as_ref()?;
            if self.lane.following_speech(l.clip)?.0 != *clip {
                return None;
            }
            return Some((
                Piece {
                    clip: *clip,
                    index: 0,
                },
                &plan.chunks.first()?.spoken,
            ));
        }
        Some((
            Piece {
                clip: l.origin,
                index,
            },
            &v.chunks.get(index)?.spoken,
        ))
    }
    /// Load an exact match or request one synthesis. A worker finishing
    /// after Skip, Stop TTS or a turn change cannot install stale audio.
    pub fn load_voice(
        &mut self,
        db: &Store,
        piece: Piece,
        key: &Synthesis,
    ) -> Result<Option<Recording>> {
        if self.voice_job(0) != Some((piece, &key.transformed)) {
            return Ok(None);
        }
        let Some(audio) = db.cached_speech(key)? else {
            return Ok(None);
        };
        Ok(self.prepare(piece, &audio)?.then_some(audio))
    }
    pub fn synthesized(
        &mut self,
        db: &mut Store,
        piece: Piece,
        key: &Synthesis,
        audio: &Recording,
        budget: usize,
    ) -> Result<bool> {
        if self.voice_job(0) != Some((piece, &key.transformed)) || !self.prepare(piece, audio)? {
            return Ok(false);
        }
        db.cache_speech(key, audio, budget)?;
        Ok(true)
    }
    pub fn failed(&mut self, db: &mut Store, piece: Piece, why: Failure) -> Result<bool> {
        if !matches!(why, Failure::Speech | Failure::RouteLost) {
            return Err(Error::Invalid("invalid voice failure"));
        }
        if self.line.as_ref().is_none_or(|l| {
            l.origin != piece.clip || l.voice.as_ref().is_none_or(|v| v.index != piece.index)
        }) {
            return Ok(false);
        }
        if self.provisional() {
            self.stop_tts(piece.clip.batch.turn as Id, 0);
            let l = self.line.as_mut().unwrap();
            l.clock.last = None;
            l.failure = Some(why);
            return Ok(true);
        }
        let line = self.line.as_ref().unwrap();
        let omitted = self.lane.fail_speech(db, line.clip, why, &line.progress);
        self.prune();
        omitted
    }
    pub fn prepare(&mut self, piece: Piece, audio: &Recording) -> Result<bool> {
        if self.voice_job(0).map(|j| j.0) != Some(piece) {
            return Ok(false);
        }
        let v = self.line.as_mut().unwrap().voice.as_mut().unwrap();
        if v.frames != 0 {
            return Ok(false);
        }
        v.cues = audio.cues(&v.chunks[v.index].spoken)?;
        v.frames = audio.frames();
        v.sealed = true;
        Ok(true)
    }
    fn validate_mapping(text: &str, cues: &[Word]) -> Result<()> {
        let mut prior = (0, 0);
        for w in cues {
            if w.start >= w.end
                || w.start < prior.0
                || w.range.start < prior.1
                || w.range.is_empty()
                || text.get(w.range.clone()).is_none()
            {
                return Err(Error::Invalid("invalid speech mapping"));
            }
            prior = (w.start, w.range.end);
        }
        Ok(())
    }
    /// Install the next set of labels just before extending one physical
    /// output span. Its position cannot advance progress until presented()
    /// confirms the final frame of the previous recording.
    pub fn join_recording(&mut self, piece: Piece, frames: u64, cues: Vec<Word>) -> Result<bool> {
        if !self.contiguous(piece) || self.voice_job(1).map(|j| j.0) != Some(piece) {
            return Ok(false);
        }
        let v = self.line.as_mut().unwrap().voice.as_mut().unwrap();
        if !v.sealed || v.joined.is_some() {
            return Ok(false);
        }
        if frames == 0 || frames > RATE as u64 * 180 {
            return Err(Error::Invalid("invalid speech stream length"));
        }
        Self::validate_mapping(&v.chunks[piece.index].spoken, &cues)?;
        v.joined = Some((frames, cues));
        Ok(true)
    }
    /// A PCM-only packet cannot change any word mapping. Grow the
    /// available range without rebuilding the alignment or moving the
    /// cursor. A separate final update still has to seal the clip.
    pub fn more_samples(&mut self, piece: Piece, frames: u64) -> Result<bool> {
        if self.piece() != Some(piece) {
            return Ok(false);
        }
        let v = self.line.as_mut().unwrap().voice.as_mut().unwrap();
        if v.sealed || frames < v.frames || frames > RATE as u64 * 180 {
            return Err(Error::Invalid("invalid speech stream length"));
        }
        v.frames = frames;
        Ok(true)
    }
    /// A packet can add PCM, timing information, or both. Until the
    /// stream is sealed the newest sample is reserved. A network stall
    /// or truncated packet must never be mistaken for the end of a step.
    pub fn extend(
        &mut self,
        piece: Piece,
        frames: u64,
        mut cues: Vec<Word>,
        sealed: bool,
    ) -> Result<bool> {
        if self.piece() != Some(piece) {
            return Ok(false);
        }
        let v = self.line.as_mut().unwrap().voice.as_mut().unwrap();
        if v.sealed || frames < v.frames || frames > RATE as u64 * 180 || (sealed && frames == 0) {
            return Err(Error::Invalid("invalid speech stream length"));
        }
        Self::validate_mapping(&v.chunks[v.index].spoken, &cues)?;
        let locked = v.at.max(v.locked_through);
        if locked > 0 {
            let entered = v.cues.partition_point(|w| w.start < locked);
            let last = v.cues[..entered].last().map_or(0, |w| w.range.end);
            let next = cues.partition_point(|w| w.range.start < last);
            cues.splice(..next, v.cues[..entered].iter().cloned());
            // Revised evidence may place an upcoming word before one we
            // have already shown. Never rewind, reorder, or claim an
            // audible word whose original boundary we could not observe.
            if let Some(previous) = v.cues[..entered].last() {
                for word in &mut cues[entered..] {
                    if word.start >= previous.start {
                        break;
                    }
                    word.start = previous.start;
                    word.end = word.end.max(word.start + 1);
                    word.estimated = true;
                    word.onsets = None;
                }
            }
        }
        v.frames = frames;
        v.sealed = sealed;
        v.cues = cues;
        Ok(true)
    }
    /// While a provider may still report timings, submit samples only
    /// through the last mapped word. A sealed clip includes measured gaps,
    /// its real tail, and estimated intervals for any missing cues.
    pub fn timed_through(&self, piece: Piece) -> u64 {
        if self.piece() != Some(piece) {
            return 0;
        }
        let Some(v) = self.line.as_ref().and_then(|l| l.voice.as_ref()) else {
            return 0;
        };
        if v.sealed {
            v.frames
        } else {
            v.cues.last().map_or(0, |w| w.end.min(v.frames))
        }
    }
    /// Source samples estimated presented, never samples buffered or submitted.
    pub fn position(&mut self, db: &mut Store, piece: Piece, frame: u64, now: u64) -> Result<bool> {
        let from = self
            .line
            .as_ref()
            .and_then(|l| l.voice.as_ref())
            .map_or(0, |v| v.unmuted_from);
        let muted = self.muted;
        self.presented(db, piece, frame, now, |start, _| !muted && start >= from)
    }
    /// Use mix-time evidence for this exact device epoch. The button's
    /// current state need not match frames buffered before it changed.
    pub fn presented(
        &mut self,
        db: &mut Store,
        piece: Piece,
        frame: u64,
        now: u64,
        audible: impl Fn(u64, u64) -> bool,
    ) -> Result<bool> {
        self.lane.tick(db, now)?;
        self.prune();
        if self.voice_job(0).map(|j| j.0) != Some(piece) {
            return Ok(false);
        }
        let l = self.line.as_mut().unwrap();
        let v = l.voice.as_mut().unwrap();
        let frame = if !v.sealed {
            frame.min(v.frames.saturating_sub(1))
        } else {
            frame
        };
        if v.frames == 0 || frame <= v.at || frame > v.frames {
            return Ok(false);
        }
        let chunk = &v.chunks[v.index];
        let start = chunk.raw.start;
        let progress = &mut l.progress;
        progress.partial_word = None;
        for w in &v.cues {
            if w.start >= frame {
                break;
            }
            let range = start + w.range.start..start + w.range.end;
            if !l.text.is_char_boundary(range.end) || range.end > chunk.raw.end {
                continue;
            }
            if range.end > progress.displayed.len() {
                progress
                    .displayed
                    .push_str(&l.text[progress.displayed.len()..range.end]);
            }
            if w.end > v.at && !w.estimated && audible(w.start, w.end.min(frame)) {
                // A repeated sentence can fill in a previously muted
                // word, but cannot duplicate or downgrade a full word.
                let i = progress.voiced.partition_point(|r| r.start < range.start);
                if progress.voiced.get(i) == Some(&range) {
                    continue;
                }
                if w.end <= frame {
                    progress.voiced.insert(i, range);
                } else {
                    progress.partial_word = Some(chunk.spoken[w.range.clone()].to_owned());
                }
            }
        }
        v.at = frame;
        v.held_cue = None;
        self.lane.progressed(l.clip);
        v.locate_phrase();
        if frame == v.frames && v.sealed {
            progress.displayed = l.text[..v.chunks[v.index].raw.end].to_owned();
            v.carry = if v.resets.binary_search(&(v.index + 1)).is_ok() {
                None
            } else {
                v.cue()
            };
            v.index += 1;
            v.sealed = v.joined.is_some();
            (v.frames, v.cues) = v.joined.take().unwrap_or_default();
            v.phrase = None;
            v.at = 0;
            v.locked_through = 0;
            v.unmuted_from = 0;
            if v.index == v.chunks.len() && !l.provisional {
                self.complete(db, now)?;
            }
        }
        self.checkpoint(db, now);
        Ok(true)
    }
    pub fn dispatch(&mut self, db: &mut Store, now: u64) -> Result<Option<Action>> {
        Ok(self.dispatch_command(db, now)?.map(|c| c.action))
    }
    pub fn dispatch_command(
        &mut self,
        db: &mut Store,
        now: u64,
    ) -> Result<Option<crate::store::Dispatch>> {
        self.tick(db, now)?;
        self.lane.dispatch_command(db, now)
    }
    pub fn observe(
        &mut self,
        db: &mut Store,
        now: u64,
        a: Action,
        success: bool,
        result: &str,
    ) -> Result<bool> {
        self.lane.observe(db, now, a, success, result)
    }
    fn interruption(&self, turn: Id, streamed: impl Into<Progress>) -> Progress {
        self.line
            .as_ref()
            .filter(|l| l.clip.batch.turn == turn as u64)
            .map(|l| l.progress.clone())
            .unwrap_or_else(|| streamed.into())
    }
    /// Retire a live turn in memory before asking storage to acknowledge
    /// Stop. No duplicate actions, even if that write never succeeds.
    pub fn end_turn(
        &mut self,
        attempt: Attempt,
        stream: Stream,
        shown: impl Into<Progress>,
        withdrawn: Option<Action>,
    ) -> crate::store::PendingStop {
        let progress = self.interruption(attempt.turn, shown);
        let cut = self
            .lane
            .detach(attempt, stream, self.current(), progress, withdrawn);
        self.discard_preview();
        self.prune();
        cut
    }
    pub fn cut(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        s: &Stream,
        streamed: impl Into<Progress>,
        steer: Option<&DraftInput>,
    ) -> Result<Option<Attempt>> {
        let progress = self.interruption(a.turn, streamed);
        self.detecting = None;
        let next = self.lane.cut(db, a, s, self.current(), progress, steer)?;
        self.discard_preview();
        self.prune();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timed_words(text: &str) -> Vec<Word> {
        crate::captions::tokens(text)
            .into_iter()
            .enumerate()
            .map(|(i, range)| Word {
                range,
                start: i as u64 * 100,
                end: i as u64 * 100 + 90,
                estimated: false,
                onsets: None,
            })
            .collect()
    }

    #[test]
    fn sentence_recovery_respects_quotes_directions_paragraphs_and_cjk() {
        for (text, at, start) in [
            ("First words. Still speaking.", 175, 0),
            ("First words. Still speaking.", 195, 195),
            ("First words. Still speaking.", 355, 200),
            ("Are you ready?” [quietly] Let’s begin.", 450, 300),
            ("Take [very. softly] a breath.", 220, 0),
            ("One more\n\nStart here", 350, 200),
            ("海。風が吹く。", 450, 200),
        ] {
            let mut v = Voice::new(text);
            v.cues = timed_words(text);
            v.at = at;
            assert_eq!(v.sentence_start(), start, "{text}");
        }
    }

    #[test]
    fn retry_holds_the_last_cue_and_keeps_entered_timings_across_late_packets() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("retry"))?;
        let mut p = Playback::new(1, true);
        let text = "First. Hold this thought now.";
        p.lane.audition(&mut db, text.into())?;
        p.tick(&mut db, 1)?;
        let piece = p.piece().unwrap();
        let mut words = timed_words(text);
        assert!(p.extend(piece, 460, words.clone(), false)?);
        assert!(p.presented(&mut db, piece, 350, 2, |a, _| a != 100)?);
        let prior = p.cue().unwrap();
        assert_eq!(&prior.text[prior.accent_from..], "thought");
        let shown = p.progress().unwrap().clone();
        assert_eq!(shown.voiced, [0..6, 12..16]);
        assert_eq!(shown.partial_word.as_deref(), Some("thought"));
        p.pause(&mut db, 3, true)?;
        assert_eq!(p.restart_sentence(Piece { index: 1, ..piece }), None);
        assert_eq!(p.restart_sentence(piece), Some(100));
        assert_eq!(p.restart_sentence(piece), Some(100));
        assert_eq!(p.cue(), Some(prior.clone()));
        assert_eq!(p.progress(), Some(&shown));
        assert!(!p.position(&mut db, piece, 350, 4)?);
        p.pause(&mut db, 5, false)?;
        words[1].start = 130;
        words[2].start = 220;
        assert!(p.extend(piece, 500, words, true)?);
        assert_eq!(p.cue(), Some(prior));
        assert!(p.position(&mut db, piece, 110, 6)?);
        assert_eq!(p.cue().unwrap().source, Some((100, 190)));
        assert_eq!(p.progress().unwrap().displayed, shown.displayed);
        assert!(p.position(&mut db, piece, 210, 7)?);
        let progress = p.progress().unwrap();
        assert_eq!(progress.voiced, [0..6, 7..11, 12..16]);
        assert_eq!(progress.partial_word, None);
        p.mute(true);
        assert!(p.position(&mut db, piece, 410, 8)?);
        assert_eq!(p.progress().unwrap().voiced, [0..6, 7..11, 12..16]);
        assert!(p.position(&mut db, piece, 500, 9)?);
        assert!(p.idle());
        assert_eq!(p.restart_sentence(piece), None);
        Ok(())
    }

    #[test]
    fn stopping_voice_during_a_repeat_keeps_the_caption_behind_the_transcript() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("handoff"))?;
        let mut p = Playback::new(1, true);
        let text = "Done. Still here now.";
        p.lane.audition(&mut db, text.into())?;
        p.tick(&mut db, 1)?;
        let piece = p.piece().unwrap();
        assert!(p.extend(piece, 400, timed_words(text), true)?);
        assert!(p.position(&mut db, piece, 340, 2)?);
        assert_eq!(p.restart_sentence(piece), Some(100));
        assert!(p.position(&mut db, piece, 110, 3)?);
        let repeated = p.cue().unwrap();
        assert_eq!(repeated.at, 6);
        p.stop_tts(0, 4);
        let silent = p.cue().unwrap();
        assert_eq!(silent.at, repeated.at);
        assert!((silent.fraction - repeated.fraction).abs() < 0.001);
        p.tick(&mut db, SECOND / 5)?;
        assert_eq!(p.progress().unwrap().displayed, text);
        assert!(p.piece().is_none());
        p.tick(&mut db, 2 * SECOND)?;
        assert!(p.idle());
        Ok(())
    }

    #[test]
    fn synthetic_stream_keeps_one_cue_per_word_and_waits_at_starvation() {
        let mut clock = CaptionClock::default();
        let mut now = 1;
        assert!(!clock.advance("hel", now));
        assert_eq!(clock.cue("hel").unwrap().text, "hel");
        now += SECOND;
        assert!(clock.advance("hel", now));
        now += SECOND;
        let text = "hello [slowly] world";
        assert!(!clock.advance(text, now));
        let here = clock.cue(text).unwrap();
        assert_eq!(here.text, "hello");
        assert_eq!(here.at, 0);
        assert!((here.fraction - 0.6).abs() < 0.001);
        assert_eq!(clock.shown(text), "hello");
        clock.hold(now + 30 * SECOND);
        now += 30 * SECOND;
        assert!(!clock.advance(text, now + SECOND / 4));
        assert_eq!(clock.cue(text).unwrap().text, "world");
        assert!(clock.advance(text, now + SECOND));
        assert_eq!(clock.shown(text), text);
    }
    #[test]
    fn silent_phrase_accent_is_on_the_current_grapheme_with_no_added_cjk_spaces() {
        let text = "[soft] きょうは";
        let mut clock = CaptionClock::default();
        assert!(!clock.advance(text, 0));
        assert_eq!(clock.cue(text).unwrap().text, "き");
        assert!(!clock.advance(text, 120_000_000));
        let cue = clock.cue(text).unwrap();
        assert_eq!(cue.text, "きょう");
        assert_eq!(&cue.text[cue.accent_from..], "う");
        assert!(!clock.advance(text, 200_000_000));
        assert!(clock.advance(text, 230_000_000));
    }
    #[test]
    fn stop_voice_keeps_the_entered_group_and_its_character_onsets() {
        let c = Cue {
            source: None,
            duration: 0.25,
            elapsed: 0.,
            past_end: 0.,
            text: "one two".into(),
            accent_from: 4,
            at: 4,
            fraction: 0.25,
            estimated: false,
            onsets: Some(std::sync::Arc::from([0, 52220, 53000])),
        };
        let text = "one two three four";
        let clock = CaptionClock::resume(text, 7, Some(c.clone()), 0);
        let resumed = clock.cue(text).unwrap();
        assert_eq!(resumed.text, c.text);
        assert_eq!(resumed.accent_from, c.accent_from);
        assert_eq!(resumed.onsets, c.onsets);
    }
    #[test]
    fn stop_tts_carries_the_fraction_into_the_silent_clock() {
        let text = "four closing";
        let mut clock = CaptionClock::resume(
            text,
            4,
            Some(Cue {
                fraction: 0.75,
                ..Default::default()
            }),
            0,
        );
        assert_eq!(clock.shown(text), "four");
        assert!((clock.cue(text).unwrap().fraction - 0.75).abs() < 0.000_001);
        assert!(!clock.advance(text, 100_000_000));
        assert_eq!(clock.shown(text), "four");
        assert!(!clock.advance(text, 110_000_000));
        assert_eq!(clock.shown(text), text);
        assert!(!clock.advance(text, 500_000_000));
        assert!(clock.advance(text, 510_000_000));
    }
}
