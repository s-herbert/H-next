//! Offline speech preparation and ElevenLabs alignment. No network, installed
//! voices, account settings or output devices. All ranges index UTF-8 bytes.
use crate::audio::{Captions, Word};
use std::{collections::VecDeque, ops::Range};
pub const RATE: u32 = 32_000;

#[derive(Debug, PartialEq, Eq)]
pub struct Utterance {
    pub raw: Range<usize>,
    pub spoken: String,
}

/// Streaming paragraph detector. Preserve raw positions through transformations.
/// Never speak code even when a fence spans chunks or contains a blank line.
pub struct Detector {
    raw: String,
    emitted: usize,
    line: usize,
    paragraph: usize,
    last: Option<(usize, usize, usize)>,
    words: usize,
    fenced: bool,
    first: bool,
    min: usize,
    max: usize,
}
impl Default for Detector {
    fn default() -> Self {
        Self::new(4, 60)
    }
}
impl Detector {
    pub fn new(min: usize, max: usize) -> Self {
        Self {
            raw: String::new(),
            emitted: 0,
            line: 0,
            paragraph: 0,
            last: None,
            words: 0,
            fenced: false,
            first: true,
            min,
            max,
        }
    }
    pub(crate) fn buffered(&self) -> &str {
        &self.raw
    }
    pub fn feed(&mut self, s: &str) -> Vec<Utterance> {
        let old = self.raw.len();
        self.raw.push_str(s);
        let mut out = vec![];
        // Count only complete lines. A run of backticks, CRLF or blank
        // separator can straddle any number of transport packets. Keep the
        // last eligible boundary instead of re-sanitizing a growing prefix.
        for (i, _) in s.match_indices('\n') {
            let end = old + i;
            let line = &self.raw[self.line..end];
            let start = self.line;
            self.line = end + 1;
            if !line.matches("```").count().is_multiple_of(2) {
                self.fenced = !self.fenced;
            }
            if self.fenced || start <= self.paragraph || !line.trim().is_empty() {
                continue;
            }
            let cut = start - 1;
            self.words += sanitize(&self.raw[self.paragraph..cut])
                .split_whitespace()
                .count();
            self.paragraph = self.line;
            if self.words == 0 || self.words < self.min {
                continue;
            }
            if !self.first
                && self.words > self.max
                && let Some((at, next, words)) = self.last.take()
            {
                out.push(self.take(at, next));
                self.words -= words;
                if self.words == 0 || self.words < self.min {
                    continue;
                }
            }
            if self.first || self.words > self.max {
                out.push(self.take(cut, self.line));
                self.words = 0;
                self.last = None;
            } else {
                self.last = Some((cut, self.line, self.words));
            }
        }
        out
    }
    pub fn finish(mut self) -> Option<Utterance> {
        let end = self.raw.len();
        let u = self.take(end, end);
        (!u.spoken.is_empty()).then_some(u)
    }
    fn take(&mut self, end: usize, next: usize) -> Utterance {
        let raw = self.emitted..end;
        let spoken = sanitize(&self.raw[raw.clone()]);
        self.emitted = next;
        self.first = false;
        Utterance { raw, spoken }
    }
}

const MARKS: [char; 11] = ['{', '}', '*', '_', '`', '~', '|', '\\', '<', '>', '⠀'];

/// Locate non-whitespace glyphs in the original response after removing
/// formatting and code fences. Used only on an interrupted Stop flush.
pub(crate) fn visible_source(raw: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut offset = 0;
    raw.split("```").enumerate().flat_map(move |(i, part)| {
        let start = offset;
        offset += part.len() + 3;
        let visible = if i % 2 == 0 { part } else { "" };
        visible
            .char_indices()
            .filter(|(_, c)| !c.is_whitespace() && !MARKS.contains(c))
            .map(move |(n, c)| (n + start, c))
    })
}

/// Display text grows monotonically even across split fences and CRLF.
/// Keep the original in the stream for persistence and Stop.
#[derive(Default)]
pub struct LiveText {
    spoken: String,
    bytes: usize,
    space: bool,
    lines: u8,
    fenced: bool,
    backticks: u8,
}
impl LiveText {
    pub fn update(&mut self, full: &str, replaced: bool) {
        if replaced {
            *self = Self::default();
        }
        let tail = &full[self.bytes..];
        self.bytes = full.len();
        for c in tail.chars() {
            if c == '`' {
                self.backticks += 1;
                if self.backticks == 3 {
                    self.backticks = 0;
                    self.fenced = !self.fenced;
                    if !self.fenced {
                        self.lines = (self.lines + 1).min(2);
                    }
                } else if !self.fenced {
                    self.space = true
                }
                continue;
            }
            self.backticks = 0;
            if self.fenced {
                continue;
            }
            if c == '\n' {
                self.lines = (self.lines + 1).min(2);
            } else if c.is_whitespace() || MARKS.contains(&c) {
                self.space = true;
            } else {
                if !self.spoken.is_empty() {
                    self.spoken.push_str(match self.lines {
                        2 => "\n\n",
                        1 => "\n",
                        _ if self.space => " ",
                        _ => "",
                    });
                }
                self.lines = 0;
                self.space = false;
                self.spoken.push(c);
            }
        }
    }
    pub fn text(&self) -> &str {
        &self.spoken
    }
}

pub fn sanitize(raw: &str) -> String {
    let mut live = LiveText::default();
    live.update(raw, false);
    if live.spoken.is_empty() {
        // Preserve H's literal fallback for a completed mark-only line.
        raw.split("```")
            .step_by(2)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .into()
    } else {
        live.spoken
    }
}

#[derive(Default)]
pub struct Continuity {
    ids: VecDeque<String>,
    text: String,
}
impl Continuity {
    pub fn remember(&mut self, id: Option<String>, spoken: &str) {
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            if self.ids.len() == 3 {
                self.ids.pop_front();
            }
            self.ids.push_back(id);
        }
        if !self.text.is_empty() {
            self.text.push(' ')
        }
        self.text.push_str(spoken);
    }
    pub fn previous(&self, model: &str) -> Option<(Vec<&str>, &str)> {
        if model == "eleven_v3" || self.text.is_empty() {
            None
        } else {
            Some((self.ids.iter().map(String::as_str).collect(), &self.text))
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Alignment {
    pub characters: Vec<String>,
    #[serde(alias = "character_start_times_seconds")]
    pub character_start_times_seconds: Vec<f64>,
    #[serde(alias = "character_end_times_seconds")]
    pub character_end_times_seconds: Vec<f64>,
}

#[derive(Debug, PartialEq)]
pub enum Problem {
    InvalidPause,
    IncompleteSample,
    TooLarge,
    Closed,
    MissingAudio,
}

#[derive(Default)]
pub struct Stitch {
    frames: u64,
    offset: u64,
    carry: Option<u8>,
    closed: bool,
    depth: usize,
    pending: Option<Word>,
    text: String,
    words: Captions,
    gaps: usize,
}
impl Stitch {
    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn cue(&self, source: u64) -> Option<&str> {
        self.words
            .cue(source)
            .map(|word| &self.text[word.range.clone()])
    }
    pub fn words(&self) -> &[Word] {
        self.words.words()
    }
    pub fn gaps(&self) -> usize {
        self.gaps
    }
    /// Input is an incremental SDK packet after base64 decoding. Deliver
    /// samples immediately. Do not concatenate all the PCM in the controller.
    pub fn packet(
        &mut self,
        bytes: &[u8],
        raw: Option<&Alignment>,
        normalized: Option<&Alignment>,
    ) -> Result<Vec<f32>, Problem> {
        if self.closed {
            return Err(Problem::Closed);
        }
        if bytes.len() > 2 * RATE as usize * 4 {
            return Err(Problem::TooLarge);
        }
        let mut pcm = Vec::with_capacity(bytes.len().div_ceil(2));
        for &byte in bytes {
            if let Some(lo) = self.carry.take() {
                pcm.push(i16::from_le_bytes([lo, byte]) as f32 / 32768.);
            } else {
                self.carry = Some(byte)
            }
        }
        self.frames += pcm.len() as u64;
        if let Some(a) = normalized.or(raw) {
            self.align(a)
        }
        Ok(pcm)
    }
    fn align(&mut self, a: &Alignment) {
        for (i, part) in a.characters.iter().enumerate() {
            let times = a
                .character_start_times_seconds
                .get(i)
                .zip(a.character_end_times_seconds.get(i));
            let Some((&start, &end)) = times
                .filter(|(s, e)| s.is_finite() && e.is_finite() && **e >= **s && **e <= 86400.)
            else {
                self.flush();
                self.gaps += 1;
                continue;
            };
            let at = |t: f64| self.offset + (t.max(0.) * RATE as f64).round() as u64;
            let (start, end) = (at(start), at(end));
            if part.is_empty() {
                self.flush()
            }
            for ch in part.chars() {
                if ch == '[' {
                    self.flush();
                    self.depth += 1;
                    continue;
                }
                if ch == ']' && self.depth > 0 {
                    self.depth -= 1;
                    continue;
                }
                if self.depth > 0 {
                    continue;
                }
                if ch.is_whitespace() {
                    self.flush();
                    continue;
                }
                if self.pending.is_none() && !self.text.is_empty() {
                    self.text.push(' ')
                }
                let i = self.text.len();
                self.text.push(ch);
                let word = self.pending.get_or_insert(Word {
                    onsets: None,
                    start,
                    end,
                    range: i..i,
                    estimated: false,
                });
                word.range.end = self.text.len();
                word.end = end;
            }
        }
    }
    fn flush(&mut self) {
        if let Some(word) = self.pending.take()
            && !self.words.append(&self.text, word)
        {
            self.gaps += 1;
        }
    }
    fn validate_end(&self) -> Result<(), Problem> {
        if self.closed {
            return Err(Problem::Closed);
        }
        if self.carry.is_some() {
            return Err(Problem::IncompleteSample);
        }
        if self.frames == self.offset {
            return Err(Problem::MissingAudio);
        }
        Ok(())
    }
    /// The pause is injected by the caller so recordings are reproducible.
    /// Its zeros are real source frames, unlike an output underrun.
    pub fn between(&mut self, ms: u32) -> Result<Vec<f32>, Problem> {
        self.validate_end()?;
        if !(400..=700).contains(&ms) {
            return Err(Problem::InvalidPause);
        }
        self.flush();
        self.depth = 0;
        let samples = RATE * ms / 1000;
        self.frames += samples as u64;
        self.offset = self.frames;
        Ok(vec![0.; samples as usize])
    }
    /// The SDK's final cumulative alignment is already represented by the
    /// incremental packets. Seal the unfinished word without ingesting it twice.
    pub fn seal(&mut self) -> Result<(), Problem> {
        self.validate_end()?;
        self.flush();
        self.closed = true;
        Ok(())
    }
}
