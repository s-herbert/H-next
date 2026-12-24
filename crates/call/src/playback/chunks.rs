//! Shared ElevenLabs chunk boundaries for provisional playback, accepted
//! speech, cache checks and replay. Input has already been made speakable.
use super::*;

const SOFT_WORDS: usize = 60;
const MAX_WORDS: usize = 160;
const MAX_GRAPHEMES: usize = 1600;

/// Prefer a finished thought. Never treat the end of the currently
/// available buffer as evidence that a sentence has ended.
fn boundary(text: &str) -> usize {
    let cap = text
        .grapheme_indices(true)
        .nth(MAX_GRAPHEMES)
        .map_or(text.len(), |(i, _)| i);
    let mut words = text[..cap]
        .split_word_bound_indices()
        .filter(|(_, s)| s.chars().any(char::is_alphanumeric));
    let Some((start, word)) = words.nth(SOFT_WORDS - 1) else {
        return hard_break(text, cap);
    };
    let target = start + word.len();
    let limit = words.nth(MAX_WORDS - SOFT_WORDS).map_or(cap, |(i, _)| i);
    let mut depth = 0usize;
    let mut ending = None;
    for (i, g) in text[..limit].grapheme_indices(true) {
        // An audio tag may start with lowercase letters. Unicode's
        // default segmentation can treat "now. [quietly] Take" as one
        // sentence. Keep the tag at the start of the next utterance.
        if let Some((end, cjk)) = ending {
            if matches!(g, "\"" | "'" | "”" | "’" | ")" | "」" | "』") {
                ending = Some((i + g.len(), cjk));
                continue;
            }
            if g.chars().all(char::is_whitespace) {
                continue;
            }
            if end < i || cjk {
                return end;
            }
            ending = None;
        }
        match g {
            "[" => depth += 1,
            "]" => depth = depth.saturating_sub(1),
            _ if depth > 0 || i < target => {}
            "。" | "！" | "？" => ending = Some((i + g.len(), true)),
            "." | "!" | "?" | "…" => ending = Some((i + g.len(), false)),
            _ => {}
        }
    }
    hard_break(text, limit)
}

/// Avoid cutting through a delivery tag or leaving it at the very end
/// of a chunk. A pathological tag longer than a whole utterance still
/// has to make progress within the same bounds as all other input.
fn hard_break(text: &str, limit: usize) -> usize {
    if limit == text.len() {
        return limit;
    }
    let mut start = None;
    let mut depth = 0usize;
    let mut direction = None;
    let mut space = None;
    let mut clause = None;
    for (i, g) in text[..limit].grapheme_indices(true) {
        match g {
            "[" => {
                if depth == 0 && start.is_none() {
                    start = Some(i);
                    if i > limit * 9 / 10 {
                        direction = Some(i);
                    }
                }
                depth += 1;
            }
            "]" if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            _ if g.chars().all(char::is_whitespace) => {
                if start.is_none() && i > limit / 2 {
                    space = Some(i);
                }
            }
            _ => {
                start = None;
                if i > limit / 2
                    && matches!(
                        g,
                        "." | ","
                            | "!"
                            | "?"
                            | ":"
                            | ";"
                            | "。"
                            | "、"
                            | "，"
                            | "！"
                            | "？"
                            | "；"
                            | "—"
                            | "…"
                    )
                    && (g.len() > 1 || text[i + g.len()..].starts_with(char::is_whitespace))
                {
                    clause = Some(i + g.len());
                }
            }
        }
    }
    clause
        .or(direction)
        .or_else(|| start.filter(|&i| i > 0))
        .or(space)
        .unwrap_or(limit)
}

pub(super) fn split_long(chunk: Utterance, text: &str) -> Vec<Utterance> {
    let mut out = vec![];
    let mut from = chunk.raw.start;
    let to = chunk.raw.end;
    while from < to {
        let s = &text[from..to];
        let cut = boundary(s);
        let spoken = s[..cut].trim();
        if !spoken.is_empty() {
            let at = from + s[..cut].len() - s[..cut].trim_start().len();
            out.push(Utterance {
                raw: at..at + spoken.len(),
                spoken: spoken.to_owned(),
            });
        }
        from += cut;
        from += text[from..to].len() - text[from..to].trim_start().len();
    }
    out
}

impl Voice {
    /// A recording of the exact uninterrupted speech remains useful even
    /// when a newer splitter would have preferred shorter sentences.
    /// Never cross an action, reset or paragraph boundary to find one.
    pub(super) fn reuse_recordings(
        &mut self,
        text: &str,
        mut cached: impl FnMut(&str) -> Result<bool>,
    ) -> Result<()> {
        if self.index != 0 || self.frames > 0 || self.chunks.len() < 2 {
            return Ok(());
        }
        let mut whole = Vec::new();
        for (number, &first) in self.resets.iter().enumerate() {
            let end = self
                .resets
                .get(number + 1)
                .copied()
                .unwrap_or(self.chunks.len());
            if end <= first + 1 {
                continue;
            }
            let raw = self.chunks[first].raw.start..self.chunks[end - 1].raw.end;
            let line = &text[raw.clone()];
            if line.len() <= 16 * 1024
                && !line.contains("\n\n")
                && line.graphemes(true).nth(MAX_GRAPHEMES).is_none()
                && cached(line)?
            {
                whole.push((
                    first..end,
                    Utterance {
                        raw,
                        spoken: line.to_owned(),
                    },
                ));
            }
        }
        if whole.is_empty() {
            return Ok(());
        }
        let mut offset = 0;
        let mut shift = 0;
        for reset in &mut self.resets {
            let mut difference = 0;
            if let Some((range, _)) = whole.get(offset)
                && range.start == *reset
            {
                difference = range.len() - 1;
                offset += 1;
            }
            *reset -= shift;
            shift += difference;
        }
        for (range, unit) in whole.into_iter().rev() {
            self.chunks.splice(range, [unit]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_script_breaks_after_a_sentence_and_keeps_the_direction() {
        let first = format!("{}ready?”", "Breathe ".repeat(59));
        let next = "[very softly] Then breathe out.";
        let text = format!("{first} {next}");
        let v = Voice::new(&text);
        assert_eq!(v.chunks.len(), 2);
        assert_eq!(v.chunks[0].spoken, first);
        assert_eq!(v.chunks[1].spoken, next);
        let mut cache = vec![];
        assert!(
            check_replay(&text, vec![], |chunk, continues| {
                if chunk == text {
                    return Ok(false);
                }
                cache.push((chunk.to_string(), continues));
                Ok(true)
            })
            .unwrap()
        );
        assert_eq!(cache, [(first, false), (next.to_owned(), true)]);
    }

    #[test]
    fn reuse_preserves_per_step_resets_and_never_combines_separate_actions() -> Result<()> {
        let lines: Vec<_> = ["A", "B", "C", "D"]
            .iter()
            .map(|name| format!("{name} {}now. Next.", "deep ".repeat(59)))
            .collect();
        let text = lines.join("\n\n");
        let mut v = Voice::replay(lines.clone(), &text);
        assert_eq!(v.resets, [0, 2, 4, 6]);
        let mut candidates = vec![];
        v.reuse_recordings(&text, |line| {
            candidates.push(line.to_owned());
            Ok(line.starts_with(['A', 'C']))
        })?;
        assert_eq!(lines, candidates);
        assert_eq!(v.resets, [0, 1, 3, 4]);
        assert_eq!(v.chunks.len(), 6);
        assert_eq!(v.chunks[0].spoken, lines[0]);
        assert_eq!(v.chunks[2].spoken, "Next.");
        assert_eq!(v.chunks[3].spoken, lines[2]);
        assert_eq!(v.chunks[5].spoken, "Next.");
        for part in &v.chunks {
            assert_eq!(text[part.raw.clone()], part.spoken);
        }
        Ok(())
    }

    #[test]
    fn long_unpunctuated_scripts_keep_unicode_ranges_and_avoid_cutting_directions() {
        for (prefix, suffix) in [
            ("slow ".repeat(159), "[very quietly] And again.".to_owned()),
            ("slow ".repeat(158), "[very quietly] And again.".to_owned()),
            ("slow ".repeat(157), "[very quietly] And again.".to_owned()),
            ("潮".repeat(159), "[深呼吸] 波が静かです。".to_owned()),
            (
                "👩🏽‍🚀".repeat(MAX_GRAPHEMES - 2),
                "[softly] Welcome.".to_owned(),
            ),
        ] {
            let text = format!("{prefix}{suffix}");
            let v = Voice::new(&text);
            assert_eq!(v.chunks.len(), 2);
            assert_eq!(v.chunks[0].spoken, prefix.trim());
            assert_eq!(v.chunks[1].spoken, suffix);
            for u in &v.chunks {
                assert_eq!(&text[u.raw.clone()], u.spoken);
                assert!(u.spoken.graphemes(true).count() <= MAX_GRAPHEMES);
            }
        }
    }
}
