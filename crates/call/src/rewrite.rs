//! Two independent, opt-in projections. The conversation, speaker, trigger
//! scans, completed tool calls and source audio always use their original data.
use crate::{
    playback::Cue,
    store::{Error, Result, Store},
};
use regex::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rule {
    pub pattern: String,
    pub replacement: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rules {
    pub send: Rule,
    pub display: Rule,
    #[serde(default)]
    pub show_directions: bool,
}

impl Rules {
    pub fn load(db: &Store) -> Result<Self> {
        Ok(db.preference("text_rules")?.unwrap_or_default())
    }
    pub fn save(&self, db: &mut Store) -> Result<()> {
        self.send.compile()?;
        self.display.compile()?;
        db.prefer("text_rules", self)
    }
}
#[derive(Clone, Debug)]
pub struct Compiled {
    expression: Regex,
    replacement: String,
    named: bool,
}

impl Rule {
    pub fn compile(&self) -> Result<Option<Compiled>> {
        if self.pattern.len() > 2048 || self.replacement.len() > 4096 {
            return Err(Error::Invalid("Pattern or replacement is too long"));
        }
        if self.pattern.is_empty() {
            return Ok(None);
        }
        let (source, flags) = self
            .pattern
            .strip_prefix('/')
            .and_then(|s| s.rsplit_once('/'))
            .filter(|(s, flags)| !s.is_empty() && flags.bytes().all(|b| b.is_ascii_lowercase()))
            .unwrap_or((&self.pattern, ""));
        for (i, f) in flags.char_indices() {
            if !"gimsu".contains(f) || flags[..i].contains(f) {
                return Err(Error::Invalid(
                    "Use the flags g, i, m, s or u at most once each",
                ));
            }
        }
        let expression = RegexBuilder::new(source)
            .case_insensitive(flags.contains('i'))
            .multi_line(flags.contains('m'))
            .dot_matches_new_line(flags.contains('s'))
            .size_limit(1024 * 1024)
            .dfa_size_limit(1024 * 1024)
            .build()
            .map_err(|_| {
                Error::Invalid(
                    "Invalid or unsupported pattern. Check the syntax or simplify the expression.",
                )
            })?;
        let named = expression.capture_names().any(|n| n.is_some());
        Ok(Some(Compiled {
            expression,
            named,
            replacement: self.replacement.clone(),
        }))
    }
}

fn add(out: &mut String, text: &str, limit: usize) -> Result<()> {
    if text.len() > limit.saturating_sub(out.len()) {
        return Err(Error::Invalid("Text replacement exceeds its size limit"));
    }
    out.push_str(text);
    Ok(())
}

impl Compiled {
    // H uses JavaScript replacement syntax. Keep captures, including missing
    // optional groups, distinct from the regex crate's greedy $name syntax.
    fn expand(&self, text: &str, m: &Captures<'_>, out: &mut String, limit: usize) -> Result<()> {
        let whole = m.get(0).unwrap();
        let mut rest = self.replacement.as_str();
        while let Some(at) = rest.find('$') {
            add(out, &rest[..at], limit)?;
            rest = &rest[at + 1..];
            let capture = |n| m.get(n).map_or("", |v| v.as_str());
            let (used, value) = match rest.as_bytes().first() {
                Some(b'$') => (1, "$"),
                Some(b'&') => (1, whole.as_str()),
                Some(96) => (1, &text[..whole.start()]),
                Some(b'\'') => (1, &text[whole.end()..]),
                Some(b'<') if self.named && rest.contains('>') => {
                    let end = rest.find('>').unwrap();
                    (end + 1, m.name(&rest[1..end]).map_or("", |v| v.as_str()))
                }
                Some(n @ b'0'..=b'9') => {
                    let first = usize::from(*n - b'0');
                    let second = rest
                        .as_bytes()
                        .get(1)
                        .filter(|b| b.is_ascii_digit())
                        .map(|b| first * 10 + usize::from(*b - b'0'));
                    if let Some(n) = second.filter(|n| (1..m.len()).contains(n)) {
                        (2, capture(n))
                    } else if (1..m.len()).contains(&first) {
                        (1, capture(first))
                    } else {
                        (0, "$")
                    }
                }
                _ => (0, "$"),
            };
            add(out, value, limit)?;
            rest = &rest[used..];
        }
        add(out, rest, limit)
    }

    fn project<'a>(
        &self,
        text: &'a str,
        limit: usize,
        mut emit: impl FnMut(Range<usize>, Range<usize>, bool),
    ) -> Result<Cow<'a, str>> {
        let mut out = String::new();
        let mut previous = 0;
        let mut found = false;
        for (i, m) in self.expression.captures_iter(text).enumerate() {
            if i >= 131_072 {
                return Err(Error::Invalid("Too many replacements in one message"));
            }
            found = true;
            let span = m.get(0).unwrap().range();
            if previous < span.start {
                let at = out.len();
                add(&mut out, &text[previous..span.start], limit)?;
                emit(at..out.len(), previous..span.start, false);
            }
            let at = out.len();
            self.expand(text, &m, &mut out, limit)?;
            previous = span.end;
            if out.len() != at {
                emit(at..out.len(), span, true);
            }
        }
        if !found {
            return Ok(Cow::Borrowed(text));
        }
        if previous < text.len() {
            let at = out.len();
            add(&mut out, &text[previous..], limit)?;
            emit(at..out.len(), previous..text.len(), false);
        }
        Ok(Cow::Owned(out))
    }

    pub fn apply<'a>(&self, text: &'a str) -> Result<Cow<'a, str>> {
        self.project(
            text,
            text.len().saturating_add(2 * 1024 * 1024),
            |_, _, _| {},
        )
    }

    /// Apply only to the revealed phrase. A replacement inherits the onset
    /// of the first source grapheme in its span. The active word, its source
    /// offset, duration, fraction and the clock remain unchanged. No matching
    /// across future words or queries into unrevealed text.
    pub fn caption(&self, c: &mut Cue) -> Result<()> {
        let mut spans = Vec::new();
        let Cow::Owned(changed) = self.project(&c.text, 8192, |out, raw, replacement| {
            spans.push((out, raw, replacement));
        })?
        else {
            return Ok(());
        };
        let current = c.accent_from;
        let Some(source) = c.text.get(current..) else {
            return Err(Error::Invalid("Invalid caption offset"));
        };
        let original = source
            .grapheme_indices(true)
            .map(|(i, _)| current + i)
            .collect::<Vec<_>>();
        let measured = c
            .onsets
            .as_deref()
            .filter(|v| v.len() == original.len() && v.is_sorted());
        let mut timing = Vec::new();
        let mut accent = changed.len();
        let mut index = 0;
        for (at, g) in changed.grapheme_indices(true) {
            while spans[index].0.end <= at {
                index += 1;
            }
            let (out, raw, replacement) = &spans[index];
            let start = raw.start + if *replacement { 0 } else { at - out.start };
            if (if *replacement {
                raw.end <= current && raw.start < current
            } else {
                start + g.len() <= current
            }) && timing.is_empty()
            {
                continue;
            }
            accent = accent.min(at);
            if let Some(onsets) = measured {
                let offset = original.partition_point(|&b| b <= start).saturating_sub(1);
                timing.push(onsets.get(offset).copied().unwrap_or_default());
            }
        }
        c.text = changed;
        c.accent_from = accent;
        c.onsets = measured.map(|_| timing.into());
        Ok(())
    }
}

impl Compiled {
    /// Apply the rule at the common boundary before adapting wire roles.
    /// Never recursively rewrite a provider object or reserialize arguments.
    pub(crate) fn messages(
        &self,
        messages: &mut [serde_json::Value],
        protocol: &str,
    ) -> Result<()> {
        use serde_json::Value;
        let mut budget = 8 * 1024 * 1024;
        let mut apply = |v: &mut Value| -> Result<()> {
            if let Value::String(raw) = v
                && !raw.is_empty()
                && let Cow::Owned(adjusted) =
                    self.project(raw, raw.len() + budget.min(2 * 1024 * 1024), |_, _, _| {})?
            {
                budget -= adjusted.len().saturating_sub(raw.len());
                *raw = adjusted;
            }
            Ok(())
        };
        for m in messages {
            if m["role"] == "tool" {
                continue;
            }
            match &mut m["content"] {
                Value::Array(parts) => {
                    for p in parts {
                        if p["type"] == "text" {
                            apply(&mut p["text"])?;
                        }
                    }
                }
                content => apply(content)?,
            }
            if matches!(protocol, "gemini" | "anthropic")
                && let Some(blocks) = m.get_mut("_private").and_then(Value::as_array_mut)
            {
                for block in blocks {
                    if (protocol == "anthropic" && block["type"] == "text"
                        || protocol == "gemini" && block["thought"] != true)
                        && let Some(text) = block.get_mut("text")
                    {
                        apply(text)?;
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct Reply<'a> {
    pub text: Cow<'a, str>,
    pub hits: Vec<Range<usize>>,
}

/// Map ordered literal hits through display changes without putting any
/// markers into the text. A replacement inherits the hit on its source.
#[derive(Default)]
struct Matches {
    found: Vec<Range<usize>>,
    i: usize,
}
impl Matches {
    fn take(&mut self, raw: &[Range<usize>], out: Range<usize>, from: Range<usize>, changed: bool) {
        if from.is_empty() || raw.is_empty() {
            return;
        }
        while self.i < raw.len() && raw[self.i].end <= from.start {
            self.i += 1;
        }
        for hit in raw[self.i..].iter().take_while(|h| h.start < from.end) {
            let range = if changed {
                out.clone()
            } else {
                let idx = |v: usize| out.start + v.clamp(from.start, from.end) - from.start;
                idx(hit.start)..idx(hit.end)
            };
            if let Some(last) = self.found.last_mut().filter(|x| x.end >= range.start) {
                last.end = last.end.max(range.end);
            } else if self.found.len() < 128 {
                self.found.push(range);
            }
        }
    }
}

/// H hides ElevenLabs directions after display substitution. Keep link
/// titles, withhold an unfinished direction and never change the stored
/// input, timing, or the text used for speech or model history.
pub fn reply<'a>(
    raw: &'a str,
    display: Option<&Compiled>,
    show_directions: bool,
    hits: &[Range<usize>],
) -> Reply<'a> {
    let mut found = Matches::default();
    let projected = display.and_then(|rule| {
        rule.project(
            raw,
            raw.len().saturating_add(2 * 1024 * 1024),
            |out, from, changed| found.take(hits, out, from, changed),
        )
        .ok()
    });
    let reply = if let Some(Cow::Owned(s)) = projected {
        Reply {
            text: Cow::Owned(s),
            hits: found.found,
        }
    } else {
        Reply {
            text: Cow::Borrowed(raw),
            hits: hits.to_owned(),
        }
    };
    if show_directions || !reply.text.contains('[') {
        return reply;
    }
    let source = reply.text.as_ref();
    let mut visible = String::with_capacity(source.len());
    let mut found = Matches::default();
    let mut copy = |from: Range<usize>| {
        let at = visible.len();
        visible.push_str(&source[from.clone()]);
        found.take(&reply.hits, at..visible.len(), from, false);
    };
    let (mut start, mut search) = (0, 0);
    while let Some(pos) = source[search..].find('[') {
        let open = search + pos;
        let Some(close) = source[open..].find(']') else {
            copy(start..open);
            start = source.len();
            break;
        };
        search = open + close + 1;
        if !source[search..].starts_with('(') {
            copy(start..open);
            start = search;
        }
    }
    copy(start..source.len());
    Reply {
        text: Cow::Owned(visible),
        hits: found.found,
    }
}

pub fn caption<'a>(display: Option<&Compiled>, raw: &'a Cue) -> Cow<'a, Cue> {
    if let Some(rule) = display {
        let mut visible = raw.clone();
        if rule.caption(&mut visible).is_ok() {
            return Cow::Owned(visible);
        }
    }
    Cow::Borrowed(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn rule(pattern: &str, replacement: &str) -> Compiled {
        Rule {
            pattern: pattern.into(),
            replacement: replacement.into(),
        }
        .compile()
        .unwrap()
        .unwrap()
    }
    #[test]
    fn reply_preserves_source_links_and_matches_inside_substitutions() {
        let raw = "🫧 [quiet]the tide [link](test) [unfinished";
        let at = raw.find("tide").unwrap();
        let hits = [
            at..at + 4,
            raw.find("link").unwrap()..raw.find("link").unwrap() + 4,
        ];
        let r = rule("tide", "[gently]水際");
        let result = reply(raw, Some(&r), false, &hits);
        assert_eq!(result.text, "🫧 the 水際 [link](test) ");
        assert_eq!(result.hits.len(), 2);
        assert_eq!(&result.text[result.hits[0].clone()], "水際");
        assert_eq!(&result.text[result.hits[1].clone()], "link");
        let hit = std::slice::from_ref(&(6..10));
        assert!(reply(raw, None, false, hit).hits.is_empty());
        let all = reply(raw, None, true, &hits);
        assert_eq!(all.text, raw);
        assert_eq!(all.hits, hits);
        assert!(!serde_json::from_value::<Rules>(json!({"send":{"pattern":"","replacement":""},"display":{"pattern":"","replacement":""}})).unwrap().show_directions);
    }
    #[test]
    fn global_literals_expansions_and_unicode() {
        assert_eq!(rule(" ", "⠀").apply("a b c").unwrap(), "a⠀b⠀c");
        assert_eq!(
            rule("/(?<v>ñ)(o)?/iu", "[$<v>/$&/$2/$12/$$/$0]")
                .apply("Ño ñ")
                .unwrap(),
            "[Ñ/Ño/o/Ñ2/$/$0] [ñ/ñ//ñ2/$/$0]"
        );
        assert_eq!(rule(r"(?m)^", "..").apply("a\nb").unwrap(), "..a\n..b");
        assert_eq!(rule("幻", "$'").apply("a幻bc").unwrap(), "abcbc");
        assert!(Rule::default().compile().unwrap().is_none());
        for pattern in ["(", "/a/giig", "/a/y", r"(foo)\1", r"(?=foo)"] {
            assert!(
                Rule {
                    pattern: pattern.into(),
                    replacement: String::new()
                }
                .compile()
                .is_err()
            );
        }
        assert!(rule("x", "$'").apply(&"x".repeat(5000)).is_err());
    }
    #[test]
    fn only_visible_prose_changes_in_native_continuations() {
        let mut parts = [
            json!({"role":"system","content":"a b"}),
            json!({"role":"user","content":[{"type":"text","text":"a b"},{"type":"image_url","image_url":{"url":"a b"}}]}),
            json!({"role":"assistant","content":"a b","reasoning_content":"a b","tool_calls":[{"arguments":"a b"}],
                "_private":[{"text":"a b","thought":true},{"text":"a b","thoughtSignature":"a b"},null]}),
            json!({"role":"tool","content":"a b"}),
        ];
        rule(" ", "-").messages(&mut parts, "gemini").unwrap();
        assert_eq!(parts[0]["content"], "a-b");
        assert_eq!(parts[1]["content"][0]["text"], "a-b");
        assert_eq!(parts[1]["content"][1]["image_url"]["url"], "a b");
        assert_eq!(parts[2]["content"], "a-b");
        assert_eq!(parts[2]["reasoning_content"], "a b");
        assert_eq!(parts[2]["tool_calls"][0]["arguments"], "a b");
        assert_eq!(parts[2]["_private"][0]["text"], "a b");
        assert_eq!(
            parts[2]["_private"][1],
            json!({"text":"a-b","thoughtSignature":"a b"})
        );
        assert_eq!(parts[3]["content"], "a b");
    }
    #[test]
    fn display_mapping_tracks_measured_graphemes_without_retiming_speech() {
        let mut c = Cue {
            source: None,
            text: "Hi e\u{301}ｘz".into(),
            accent_from: 3,
            at: 15,
            duration: 1.,
            elapsed: 0.5,
            past_end: 0.,
            fraction: 0.5,
            estimated: false,
            onsets: Some([0, 42000, 50000].into()),
        };
        rule("Hi|ｘ", "ok!").caption(&mut c).unwrap();
        assert_eq!(c.text, "ok! e\u{301}ok!z");
        assert_eq!(c.accent_from, 4);
        assert_eq!(
            &**c.onsets.as_ref().unwrap(),
            &[0, 42000, 42000, 42000, 50000]
        );
        assert_eq!((c.at, c.fraction, c.duration), (15, 0.5, 1.));
        rule(r"\b", "*").caption(&mut c).unwrap();
        assert_eq!(c.text, "*ok*! *e\u{301}ok*!*z*");
        assert_eq!(
            &**c.onsets.as_ref().unwrap(),
            &[0, 0, 42000, 42000, 42000, 42000, 50000, 50000, 50000]
        );
        rule(r".+", "").caption(&mut c).unwrap();
        assert!(c.text.is_empty() && c.onsets.unwrap().is_empty());
    }
}
