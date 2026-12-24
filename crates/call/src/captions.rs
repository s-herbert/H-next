//! Coordinates of what was written, what was sent for synthesis, and what
//! actually has time evidence. Never use provider offsets to slice Rust text.
use crate::{
    audio::Word,
    speech::{Alignment, RATE},
};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Default)]
pub struct Pronunciation {
    rules: Vec<(regex::Regex, String)>,
}
impl Pronunciation {
    /// Literal whole words, longest match first, without recursively expanding
    /// the result. No private aliases or vocabulary are shipped with the app.
    pub fn new(rules: &[(String, String)]) -> Result<Self, &'static str> {
        if rules.len() > 128 {
            return Err("Too many pronunciation rules");
        }
        let mut rules = rules.to_vec();
        rules.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
        let mut out = vec![];
        let mut seen = std::collections::HashSet::new();
        for (source, replacement) in rules {
            let source = source.trim();
            if source.is_empty()
                || source.len() > 128
                || !seen.insert(source.to_lowercase())
                || replacement.trim().is_empty()
                || replacement.len() > 256
            {
                return Err("Use one unique, nonempty phrase and pronunciation per line");
            }
            let edge = |c: char| {
                if c.is_alphanumeric() || c == '_' {
                    r"\b"
                } else {
                    ""
                }
            };
            let pattern = format!(
                "(?i){}{}{}",
                edge(source.chars().next().unwrap()),
                regex::escape(source),
                edge(source.chars().last().unwrap())
            );
            out.push((
                regex::Regex::new(&pattern).map_err(|_| "Invalid pronunciation")?,
                replacement.trim().to_owned(),
            ));
        }
        Ok(Self { rules: out })
    }
    pub fn apply(&self, text: &str) -> Mapped {
        let mut mapped = Mapped::default();
        let mut hits = vec![];
        for (pattern, replacement) in &self.rules {
            for m in pattern.find_iter(text) {
                hits.push((m.range(), replacement));
            }
        }
        hits.sort_by_key(|(r, _)| r.start);
        let mut pos = 0;
        for (range, s) in hits {
            if range.start < pos {
                continue;
            }
            mapped.original(&text[pos..range.start], pos);
            let start = mapped.spoken.len();
            mapped.spoken.push_str(s);
            mapped.segments.push(Segment {
                to: start..mapped.spoken.len(),
                from: range.clone(),
                replace: true,
            });
            pos = range.end;
        }
        mapped.original(&text[pos..], pos);
        mapped
    }
}

#[derive(Default)]
pub struct Mapped {
    pub spoken: String,
    segments: Vec<Segment>,
}
struct Segment {
    to: Range<usize>,
    from: Range<usize>,
    replace: bool,
}
impl Mapped {
    fn original(&mut self, s: &str, at: usize) {
        if s.is_empty() {
            return;
        }
        let start = self.spoken.len();
        self.spoken.push_str(s);
        self.segments.push(Segment {
            to: start..self.spoken.len(),
            from: at..at + s.len(),
            replace: false,
        });
    }
    fn raw(&self, r: &Range<usize>) -> Range<usize> {
        let a = &self.segments[self.segments.partition_point(|s| s.to.end <= r.start)];
        let b = &self.segments[self.segments.partition_point(|s| s.to.end < r.end)];
        let start = if a.replace {
            a.from.start
        } else {
            a.from.start + (r.start - a.to.start)
        };
        let end = if b.replace {
            b.from.end
        } else {
            b.from.start + (r.end - b.to.start)
        };
        start..end
    }

    // Only attach character timings when the text used for the stamps
    // and the text on screen have identical logical clusters. An alias
    // still gets the duration of its entire spoken expansion.
    fn exact_spelling(&self, range: &Range<usize>) -> bool {
        let i = self.segments.partition_point(|s| s.to.end <= range.start);
        self.segments
            .get(i)
            .is_some_and(|s| !s.replace && range.end <= s.to.end)
    }
    /// Prefer the unnormalized provider track (the exact synthesis input).
    /// When only normalized speech is available, keep the words on either
    /// side of an expansion and interpolate *only* the unaligned interval.
    /// Never invent a duration for an unfinished streaming tail.
    pub fn align(&self, packets: &[Alignment], frames: u64, sealed: bool) -> Vec<Word> {
        let mut joined = String::new();
        let mut stamps = vec![];
        let mut times_in_order = 0;
        for a in packets {
            for (i, s) in a.characters.iter().enumerate() {
                let at = joined.len();
                joined.push_str(if s.is_empty() { " " } else { s });
                let Some((start, end)) = a
                    .character_start_times_seconds
                    .get(i)
                    .zip(a.character_end_times_seconds.get(i))
                else {
                    continue;
                };
                if !start.is_finite()
                    || !end.is_finite()
                    || end <= start
                    || *end > 180.0
                    || *end <= 0.
                {
                    continue;
                }
                let start = (start.max(0.) * RATE as f64).round() as u64;
                let end = (*end * RATE as f64).round() as u64;
                if start >= end || start < times_in_order {
                    continue;
                }
                times_in_order = start;
                // Some fixtures and adapters pack multiple words into a
                // single timestamp. That describes the group, not its
                // individual word onsets. Divide only this measured span.
                if s.chars().nth(1).is_some() && tokens(s).len() > 1 {
                    let n = s.graphemes(true).count() as u64;
                    let boundary = |i: u64| start + (end - start) * i / n;
                    for (i, (offset, g)) in s.grapheme_indices(true).enumerate() {
                        let (a, b) = (boundary(i as u64), boundary(i as u64 + 1));
                        if b > a {
                            stamps.push((at + offset..at + offset + g.len(), a, b, true));
                        }
                    }
                } else {
                    stamps.push((at..joined.len(), start, end, false));
                }
            }
        }
        let input = tokens(&self.spoken);
        let mut measured = vec![None; input.len()];
        let mut glyphs = vec![None; input.len()];
        let raw_prefix = self.spoken.starts_with(&joined);
        let matches =
            (!raw_prefix).then(|| match_normalized(&self.spoken, &input, &joined, sealed));
        let mut j = 0;
        for (i, range) in input.iter().enumerate() {
            let r = if let Some(matches) = &matches {
                let Some(at) = &matches[i] else { continue };
                at
            } else {
                if range.end > joined.len() {
                    break;
                }
                range
            };
            while j < stamps.len() && stamps[j].0.end <= r.start {
                j += 1
            }
            let mut k = j;
            while k < stamps.len() && stamps[k].0.start < r.end {
                k += 1
            }
            if k > j {
                let start = stamps[j].1;
                // The last label can be a short punctuation mark whose
                // timestamp overlaps a longer vowel. Do not cut that vowel
                // short or credit a clipped word as fully spoken.
                let measured_end = stamps[j..k].iter().map(|s| s.2).max().unwrap();
                let end = measured_end.min(if sealed { frames } else { u64::MAX });
                if start < end {
                    let partial = stamps[j].0.start > r.start
                        || stamps[k - 1].0.end < r.end
                        || measured_end > end
                        || stamps[j..k].iter().any(|s| s.3)
                        || stamps[j..k].windows(2).any(|a| a[0].0.end < a[1].0.start);
                    if !partial
                        && self.exact_spelling(range)
                        && self.spoken[range.clone()] == joined[r.clone()]
                    {
                        glyphs[i] = onsets(&joined, r, &stamps[j..k], start, end);
                    }
                    measured[i] = Some((start, end, partial));
                }
            }
        }
        let mut i = 0;
        let mut cursor = 0;
        while i < input.len() {
            if let Some((_, end, _)) = measured[i] {
                cursor = end;
                i += 1;
                continue;
            }
            let lo = i;
            while i < input.len() && measured[i].is_none() {
                i += 1
            }
            if i == input.len() && !sealed {
                break;
            }
            let right = measured.get(i).and_then(|x| *x).map_or(frames, |m| m.0);
            let width = right.saturating_sub(cursor);
            let count = (i - lo) as u64;
            if width >= count {
                for n in 0..count {
                    measured[lo + n as usize] = Some((
                        cursor + width * n / count,
                        cursor + width * (n + 1) / count,
                        true,
                    ));
                }
            } else if i == input.len() && lo > 0 && raw_prefix && input[lo].start >= joined.len() {
                // The last measured word occupies all remaining audio and
                // the response never labeled the suffix. Don't steal its
                // time or assign speech to words with no provider evidence.
                // The full text still settles when this clip drains.
                break;
            } else if let Some((a, b, _)) = lo
                .checked_sub(1)
                .and_then(|j| measured[j])
                .or_else(|| measured.get(i).copied().flatten())
            {
                // No free samples between anchors. Use a shared interval
                // instead of dropping the intervening caption. The next
                // distinct onset is fixed and the entire group is estimated.
                measured[lo..i].fill(Some((a, b, true)));
            }
        }
        // Several spellings can share a provider start (numbers, dates,
        // initialisms). Simply seeking to the last start hides all but one.
        // Divide only that span, leaving all later distinct anchors intact.
        let mut i = 0;
        while let Some(Some((start, mut end, _))) = measured.get(i).copied() {
            let first = i;
            i += 1;
            while let Some(Some((a, b, _))) = measured.get(i) {
                if *a != start {
                    end = end.min(*a);
                    break;
                }
                end = end.max(*b);
                i += 1;
            }
            if i == first + 1 {
                continue;
            }
            let n = (i - first) as u64;
            let length = end.saturating_sub(start);
            for (j, m) in measured[first..i].iter_mut().enumerate() {
                let j = j as u64;
                let a = start + length * j / n;
                let b = start + length * (j + 1) / n;
                *m = Some((a, b.max(a + 1), true));
            }
            glyphs[first..i].fill(None);
        }
        // A substitution can span any number of words. A later packet
        // may only contain part of the final token. Withhold the entire
        // spelling until all of its spoken tokens have timing evidence.
        let attaches = |i: usize| {
            let left = &input[i - 1];
            let right = &input[i];
            let gap = &self.spoken[left.end..right.start];
            // A merged range is a slice of the original dialogue. Never
            // pull a bracketed direction or paragraph break into a cue.
            self.raw(left).end > self.raw(right).start
                || (is_symbol(&self.spoken[right.clone()])
                    && gap.trim().is_empty()
                    && !gap.contains("\n\n"))
        };
        let mut ready = input.len();
        if !sealed {
            while ready > 0 && measured[ready - 1].is_none() {
                ready -= 1;
            }
            // Keep the range stable across packet boundaries. An emoji
            // arriving one packet after its word must not get discarded
            // as a revision to a cue which has already entered.
            while ready > 0 && ready < input.len() && attaches(ready) {
                ready -= 1;
            }
        }
        let mut out: Vec<Word> = vec![];
        for (i, ((r, t), timing)) in input
            .iter()
            .zip(measured.iter())
            .zip(glyphs)
            .take(ready)
            .enumerate()
        {
            let Some((start, end, estimated)) = *t else {
                continue;
            };
            let range = self.raw(r);
            if let Some(last) = out.last_mut()
                && (last.range.end > range.start
                    || (attaches(i) && last.range.end == self.raw(&input[i - 1]).end))
            {
                last.end = last.end.max(end);
                last.range.end = range.end.max(last.range.end);
                last.estimated |= estimated;
                last.onsets = None;
            } else {
                out.push(Word {
                    onsets: timing,
                    start,
                    end,
                    estimated,
                    range,
                });
            }
        }
        out
    }
}

/// Provider entries may be one scalar, a whole grapheme, or several
/// letters. Combining marks use the first scalar's onset. A timestamp
/// spanning multiple glyphs gives no evidence for their relative timing.
fn onsets(
    text: &str,
    range: &Range<usize>,
    stamps: &[(Range<usize>, u64, u64, bool)],
    start: u64,
    end: u64,
) -> Option<Arc<[u16]>> {
    let mut times = Vec::new();
    let mut next = 0;
    for (offset, _) in text[range.clone()].grapheme_indices(true) {
        let at = range.start + offset;
        while stamps.get(next)?.0.end <= at {
            next += 1;
        }
        let (span, stamp, _, _) = &stamps[next];
        if span.start != at || *stamp >= end {
            return None;
        }
        let fraction = (*stamp - start) * u64::from(u16::MAX) / (end - start);
        times.push(fraction as u16);
    }
    (times.len() > 1).then(|| times.into())
}
/// Rejoin the two spellings using nearby runs of matching words. Skip
/// expansions instead of assigning the first "nine" to the *second*
/// word in "9 nine". Don't commit an ambiguous normalized tail while a
/// later packet can still supply a better anchor. Work per gap is bounded.
fn match_normalized(
    source: &str,
    input: &[Range<usize>],
    track: &str,
    sealed: bool,
) -> Vec<Option<Range<usize>>> {
    let reported = tokens(track);
    let keys = |s: &str, ranges: &[Range<usize>]| {
        ranges
            .iter()
            .map(|r| key(&s[r.clone()]))
            .collect::<Vec<_>>()
    };
    let expected = keys(source, input);
    let heard = keys(track, &reported);
    let mut matches = vec![None; input.len()];
    let (mut i, mut j) = (0, 0);
    while i < expected.len() && j < heard.len() {
        if expected[i] != heard[j] {
            let mut best = None;
            for a in i..expected.len().min(i + 12) {
                for b in j..heard.len().min(j + 24) {
                    if expected[a] != heard[b] {
                        continue;
                    }
                    let run = expected[a..]
                        .iter()
                        .zip(&heard[b..])
                        .take(8)
                        .take_while(|(x, y)| x == y)
                        .count();
                    if !sealed && run == 1 && b + 1 == heard.len() {
                        continue;
                    }
                    let score = (run, a > i && b > j, std::cmp::Reverse(a - i + b - j));
                    if best.is_none_or(|(prev, _, _)| score > prev) {
                        best = Some((score, a, b));
                    }
                }
                if best.is_some() {
                    break;
                }
            }
            let Some((_, a, b)) = best else {
                if !sealed {
                    break;
                }
                // Try to recover a final stable suffix after a long mismatch.
                let n = expected[i..]
                    .iter()
                    .rev()
                    .zip(heard[j..].iter().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                if n == 0 {
                    break;
                }
                i = expected.len() - n;
                j = heard.len() - n;
                continue;
            };
            i = a;
            j = b;
        }
        matches[i] = Some(reported[j].clone());
        i += 1;
        j += 1;
    }
    matches
}

fn key(text: &str) -> String {
    let plain = text.trim_matches(|c: char| c.is_ascii_punctuation());
    if plain.is_empty() {
        text.into()
    } else {
        plain.to_lowercase()
    }
}
fn is_symbol(text: &str) -> bool {
    text.chars().all(
        |c| matches!(c,'\u{1f000}'..='\u{1faff}'|'\u{2600}'..='\u{27bf}'|'\u{fe0f}'|'\u{200d}'),
    )
}
/// Bracketed delivery directions don't appear as caption words. For scripts
/// without spaces, permit a cue at each grapheme instead of one per paragraph.
pub fn tokens(s: &str) -> Vec<Range<usize>> {
    let mut depth = 0;
    let mut start = None;
    let mut out = vec![];
    for (i, c) in s.grapheme_indices(true) {
        let ch = c.chars().next().unwrap();
        let cjk =
            matches!(ch,'\u{3040}'..='\u{30ff}'|'\u{3400}'..='\u{9fff}'|'\u{20000}'..='\u{2ffff}');
        if ch == '[' {
            depth += 1
        }
        if depth > 0 || ch.is_whitespace() || cjk {
            if let Some(a) = start.take() {
                out.push(a..i);
            }
            if ch == ']' && depth > 0 {
                depth -= 1
            }
            if cjk && depth == 0 {
                out.push(i..i + c.len())
            }
        } else if start.is_none() {
            start = Some(i)
        }
    }
    if let Some(i) = start {
        out.push(i..s.len())
    }
    out
}

/// H's rapid-speech units. Measure after splitting on phrase endings and
/// maximum group duration. A unit remains stable once its first word enters.
pub fn phrases(
    text: &str,
    words: &[Word],
    transition: u64,
    mut fits: impl FnMut(&str) -> bool,
) -> Vec<Range<usize>> {
    let join = |n: usize| {
        n < words.len()
            && words[n].start.saturating_sub(words[n - 1].start) < transition
            && !text[words[n - 1].range.end..words[n].range.start].contains("\n\n")
            && !text[words[n - 1].range.clone()]
                .trim_end_matches(['"', '\'', '”', '’', ')'])
                .ends_with(['.', '!', '?', ';', ':', '。', '！', '？'])
    };
    let size = |a: usize, b: usize| {
        text[words[a].range.start..words[b].range.end]
            .chars()
            .count()
    };
    let mut out = vec![];
    let mut i = 0;
    while i < words.len() {
        let mut end = i + 1;
        while end - i < 5 && join(end) && size(i, end) <= 40 {
            if end - i >= 3
                && words[end].start.saturating_sub(words[i].start) >= transition
                && join(end + 1)
                && (end - i + 2 > 5 || join(end + 2) || size(i, end + 1) > 40)
            {
                break;
            }
            end += 1;
        }
        if end - i < 3 {
            end = i + 1
        }
        while i < end {
            let mut next = i + 1;
            while next < end && fits(&text[words[i].range.start..words[next].range.end]) {
                next += 1;
            }
            out.push(i..next);
            i = next;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn times(s: &str) -> Alignment {
        let n = s.chars().count();
        Alignment {
            characters: s.chars().map(|c| c.to_string()).collect(),
            character_start_times_seconds: (0..n).map(|i| i as f64 * 0.01).collect(),
            character_end_times_seconds: (1..=n).map(|i| i as f64 * 0.01).collect(),
        }
    }
    #[test]
    fn held_vowel_and_combining_mark_follow_character_evidence() {
        let text = "e\u{301}lan";
        let mut track = times(text);
        track.character_start_times_seconds = vec![0., 0.01, 0.7, 0.8, 0.9];
        track.character_end_times_seconds = vec![0.01, 0.7, 0.8, 0.9, 1.];
        let mapped = Pronunciation::default().apply(text);
        let result = mapped.align(&[track.clone()], 32_000, true);
        let onsets = result[0].onsets.as_ref().unwrap();
        assert_eq!(onsets.as_ref(), &[0, 45874, 52428, 58981]);
        track.character_start_times_seconds[2] = f64::NAN;
        assert!(mapped.align(&[track], 32_000, true)[0].onsets.is_none());
        let alias = Pronunciation::new(&[("one".into(), "won".into())])
            .unwrap()
            .apply("one");
        assert!(
            alias.align(&[times("won")], 32000, true)[0]
                .onsets
                .is_none()
        );
    }
    #[test]
    fn multiple_unicode_expansions_and_normalized_digits() {
        let raw = "[calm] Hé MD, meet AD at 9 🕘 tomorrow.";
        let mapped =
            Pronunciation::new(&[("md".into(), "em dee".into()), ("AD".into(), "秋".into())])
                .unwrap()
                .apply(raw);
        assert_eq!(mapped.spoken, "[calm] Hé em dee, meet 秋 at 9 🕘 tomorrow.");
        let track = mapped.align(&[times(&mapped.spoken)], 32000, true);
        assert_eq!(
            track
                .iter()
                .map(|w| &raw[w.range.clone()])
                .collect::<Vec<_>>(),
            ["Hé", "MD,", "meet", "AD", "at", "9 🕘", "tomorrow."]
        );
        assert_eq!(track[1].end, 17 * 320);
        assert!(!track.iter().any(|w| w.estimated));
        let normalized = mapped.align(&[times(&mapped.spoken.replace('9', "nine"))], 32000, true);
        assert!(normalized[5].estimated);
        assert!(!normalized.last().unwrap().estimated);
        assert_eq!(
            normalized.last().unwrap().range,
            track.last().unwrap().range
        );
    }
    #[test]
    fn wait_for_the_whole_pronunciation_across_packets() {
        let text = "call ABC now";
        let map = Pronunciation::new(&[("ABC".into(), "ay bee see".into())])
            .unwrap()
            .apply(text);
        for incomplete in ["call ay", "call ay bee ", "call ay bee se"] {
            let words = map.align(&[times(incomplete)], 32_000, false);
            assert_eq!(words.len(), 1);
            assert_eq!(&text[words[0].range.clone()], "call")
        }
        let words = map.align(&[times("call ay bee see")], 32_000, false);
        assert_eq!(words.len(), 2);
        assert_eq!(&text[words[1].range.clone()], "ABC");
        assert_eq!(words[1].end, 15 * 320);
    }
    #[test]
    fn preserve_gaps_untimed_words_and_an_open_tail() {
        let raw = "a 😌 b c";
        let mapped = Pronunciation::default().apply(raw);
        assert_eq!(mapped.align(&[], 300, true).len(), 3);
        assert!(mapped.align(&[], 300, false).is_empty());
        let mut a = times(raw);
        a.character_end_times_seconds[4] = f64::NAN;
        let result = mapped.align(&[a], 2500, true);
        assert!(!result[0].estimated && result[1].estimated && !result[2].estimated);
        assert_eq!(result[2].start, 6 * 320);
        assert!(mapped.align(&[times("a 😌 ")], 32000, false).len() == 1);
    }
    #[test]
    fn packet_splits_cannot_hide_an_emoji_or_reveal_a_voice_direction() {
        let raw = "Here 🫶 [quietly] 🌸 and\n\n🌊 gone";
        let map = Pronunciation::default().apply(raw);
        assert!(map.align(&[times("Here ")], 32000, false).is_empty());
        let started = map.align(&[times("Here 🫶 ")], 32000, false);
        assert_eq!(started.len(), 1);
        let words = map.align(&[times(raw)], 32000, true);
        assert_eq!(words[0], started[0]);
        assert_eq!(
            words
                .iter()
                .map(|w| &raw[w.range.clone()])
                .collect::<Vec<_>>(),
            ["Here 🫶", "🌸", "and", "🌊", "gone"]
        );
    }
    #[test]
    fn a_short_final_mark_cannot_truncate_a_held_vowel() {
        let mut labels = times("oh!");
        labels.character_end_times_seconds[1] = 0.4;
        let map = Pronunciation::default().apply("oh!");
        let full = map.align(std::slice::from_ref(&labels), 32000, true);
        assert_eq!(full[0].end, 12800);
        assert!(!full[0].estimated);
        let clipped = map.align(&[labels], 6400, true);
        assert_eq!(clipped[0].end, 6400);
        assert!(clipped[0].estimated);
    }

    #[test]
    fn keep_reliable_anchors_through_normalization_and_repetitions() {
        let map = Pronunciation::default().apply("at 9 nine bells and 3 more again");
        let early = map.align(&[times("at nine ")], 32000, false);
        assert_eq!(early.len(), 1);
        let full = map.align(
            &[times("at nine nine bells and three more again")],
            32000,
            true,
        );
        assert_eq!(full.len(), 8);
        assert_eq!(full[2].start, 8 * 320);
        assert_eq!(full[3].start, 13 * 320);
        assert_eq!(full[6].start, 29 * 320);
        assert_eq!(
            full.iter().map(|w| w.estimated).collect::<Vec<_>>(),
            [false, true, false, false, false, true, false, false]
        );
        assert!(full[2].onsets.is_some());
        let pack = Alignment {
            characters: vec!["a b c".into()],
            character_start_times_seconds: vec![0.5],
            character_end_times_seconds: vec![1.],
        };
        let words = Pronunciation::default()
            .apply("a b c")
            .align(&[pack], 32000, true);
        assert_eq!(words.len(), 3);
        assert_eq!(words[1].start, 22400);
        assert!(words.iter().all(|w| w.estimated));
        let mut track = times("eye");
        track.character_end_times_seconds[1] = 0.;
        assert!(
            Pronunciation::default()
                .apply("eye")
                .align(&[track], 32000, true)[0]
                .estimated
        );
    }
    #[test]
    fn touching_anchors_and_identical_labels_never_erase_an_interior_word() {
        let raw = "one two [quietly] three now";
        let mapped = Pronunciation::default().apply(raw);
        let names = |words: &[Word]| {
            words
                .iter()
                .map(|w| &raw[w.range.clone()])
                .collect::<Vec<_>>()
        };
        for (a, b) in [(0.0, 0.0), (0.0, 0.5)] {
            let packet = Alignment {
                characters: vec![
                    "one ".into(),
                    "two ".into(),
                    "[quietly] ".into(),
                    "three ".into(),
                    "now".into(),
                ],
                character_start_times_seconds: vec![0., a, 0., 0.5, 0.9],
                character_end_times_seconds: vec![0.5, b, 0., 0.75, 1.],
            };
            let words = mapped.align(&[packet], RATE as u64, true);
            assert_eq!(names(&words), ["one", "two", "three", "now"]);
            assert_eq!(
                words
                    .iter()
                    .map(|w| (w.start, w.end, w.estimated))
                    .collect::<Vec<_>>(),
                [
                    (0, 8000, true),
                    (8000, 16000, true),
                    (16000, 24000, false),
                    (28800, 32000, false)
                ]
            );
            assert!(words[..2].iter().all(|w| w.onsets.is_none()));
        }
    }
    #[test]
    fn a_missing_suffix_never_takes_a_measured_word_out_of_the_mix() {
        let map = Pronunciation::default().apply("Wait for me.");
        let labels = times("Wait");
        let exact = map.align(std::slice::from_ref(&labels), 1280, true);
        assert_eq!(exact.len(), 1);
        assert_eq!(
            (exact[0].start, exact[0].end, exact[0].estimated),
            (0, 1280, false)
        );
        let with_tail = map.align(&[labels], 3200, true);
        assert_eq!(with_tail.len(), 3);
        assert_eq!(with_tail[0], exact[0]);
        assert_eq!(with_tail[1].start, 1280);
        assert!(with_tail[1..].iter().all(|w| w.estimated));
    }
    #[test]
    fn missing_leading_or_trailing_label_uses_only_available_speech() {
        let raw = "one two three";
        let mapped = Pronunciation::default().apply(raw);
        let packet = Alignment {
            characters: vec!["one ".into(), "two ".into(), "three".into()],
            character_start_times_seconds: vec![0., 0., 0.],
            character_end_times_seconds: vec![0., 1., 0.],
        };
        assert_eq!(
            mapped
                .align(std::slice::from_ref(&packet), 32000, false)
                .len(),
            2
        );
        let words = mapped.align(&[packet], 32000, true);
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].start, 0);
        assert_eq!(words[2].end, 32000);
        assert!(words.iter().all(|w| w.estimated));
        assert!(words.windows(2).all(|w| w[0].end == w[1].start));
    }
    #[test]
    fn larger_rapid_groups_respect_width_and_punctuation() {
        let s = "a b c d e f g h i j";
        let words: Vec<_> = tokens(s)
            .into_iter()
            .enumerate()
            .map(|(i, range)| Word {
                onsets: None,
                start: i as u64 * 200,
                end: i as u64 * 200 + 80,
                range,
                estimated: false,
            })
            .collect();
        assert_eq!(phrases(s, &words, 420, |_| true), vec![0..3, 3..6, 6..10]);
        assert_eq!(
            phrases(s, &words[..5], 420, |t| t.len() < 5),
            vec![0..2, 2..4, 4..5]
        );
        assert_eq!(phrases(s, &words[..2], 420, |_| true), vec![0..1, 1..2]);
    }
}
