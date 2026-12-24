//! A display-only cursor for the first speech proposal in a request. The
//! full, unmodified fragments still go through strict validation at the end.
use super::*;

#[derive(Default)]
pub(super) struct Preview {
    // The leading index can change when Responses closes its reasoning
    // blocks. A text delta may also arrive after a whitespace placeholder.
    origin: Option<u64>,
    parsed: usize,
    header: usize,
    decoded: String,
    sealed: bool,
    plain: usize,
    has_plain: bool,
}

pub struct Change<'a> {
    pub text: &'a str,
    pub replaced: bool,
}

impl Stream {
    /// None means no new displayable bytes. Reasoning, usage, trailing
    /// actions and partial escapes never make the host rebuild its caption.
    pub fn preview(&mut self) -> Option<Change<'_>> {
        let first = self.first();
        let c = &mut self.preview;
        let delta = &self.text[c.plain..];
        c.plain = self.text.len();
        c.has_plain |= !delta.trim().is_empty();
        let speech = self
            .calls
            .get(&first)
            .filter(|f| !c.has_plain && f.name == "speak");
        let key = speech.map(|_| first);
        let replaced = c.origin != key;
        if replaced {
            c.origin = key;
            c.decoded.clear();
            c.parsed = 0;
            c.header = 0;
            c.sealed = false;
        }
        if let Some(f) = speech {
            let before = c.decoded.len();
            c.decode(&f.arguments);
            (replaced || before != c.decoded.len()).then_some(Change {
                text: &c.decoded,
                replaced,
            })
        } else {
            (replaced || !delta.is_empty()).then_some(Change {
                text: &self.text,
                replaced,
            })
        }
    }
}

impl Fragment {
    // Stop and transport failure expose exactly the same complete prefix,
    // even when the worker was cut between two halves of a surrogate.
    pub(super) fn dialogue(&self) -> Option<String> {
        let mut c = Preview::default();
        c.decode(&self.arguments);
        (c.header == HEADER.len()).then_some(c.decoded)
    }
}
const HEADER: &[u8] = br#"{"text":""#;
impl Preview {
    // Match only {"text":"... . Whitespace may split a field or delimiter.
    // Everything else stays in the inspection record for the terminal.
    fn decode(&mut self, args: &str) {
        if self.sealed {
            return;
        }
        let bytes = args.as_bytes();
        while self.header < HEADER.len() {
            let Some(&b) = bytes.get(self.parsed) else {
                return;
            };
            if b == HEADER[self.header] {
                self.header += 1;
            } else if !matches!(self.header, 0 | 1 | 7 | 8)
                || !matches!(b, b' ' | b'\n' | b'\r' | b'\t')
            {
                self.sealed = true;
                return;
            }
            self.parsed += 1;
        }
        while self.parsed < bytes.len() {
            let start = self.parsed;
            while let Some(&b) = bytes.get(self.parsed) {
                if b == b'"' || b == b'\\' || b < 32 {
                    break;
                }
                self.parsed += 1;
            }
            self.decoded.push_str(&args[start..self.parsed]);
            if self.parsed == bytes.len() {
                return;
            }
            if bytes[self.parsed] != b'\\' {
                self.sealed = true;
                return;
            }
            // serde_json decodes each escape, including a surrogate pair.
            // Retain at most 11 bytes of an incomplete escape for next time.
            let rest = &args[self.parsed..];
            let Some(&code) = rest.as_bytes().get(1) else {
                return;
            };
            let mut count = if code == b'u' { 6 } else { 2 };
            if count == 6
                && let Some(hi) = rest.get(2..6).and_then(|s| u16::from_str_radix(s, 16).ok())
                && (0xd800..=0xdbff).contains(&hi)
            {
                count = 12;
            }
            if rest.len() < count {
                return;
            }
            let Some(ch) = rest
                .get(..count)
                .and_then(|s| serde_json::from_str::<char>(&format!("\"{s}\"")).ok())
            else {
                self.sealed = true;
                return;
            };
            self.decoded.push(ch);
            self.parsed += count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_split_matches_the_complete_leading_word_without_looking_past_an_action() {
        let s = r#"  { "text" : "Hi \uD83C\uDF0A \"OK\" \t\\ \n你好" }"#;
        for i in s.char_indices().map(|(i, _)| i) {
            let mut stream = Stream::default();
            let fragment = Fragment {
                name: "speak".into(),
                arguments: s[..i].into(),
                ..Default::default()
            };
            stream.calls.insert(1, fragment.clone());
            assert!(stream.preview().is_none());
            stream.calls.insert(0, fragment);
            assert_eq!(stream.dialogue(), stream.preview().unwrap().text);
            assert!(stream.preview().is_none());
            stream
                .calls
                .get_mut(&0)
                .unwrap()
                .arguments
                .push_str(&s[i..]);
            let _ = stream.preview();
            assert_eq!(stream.preview.decoded, "Hi 🌊 \"OK\" \t\\ \n你好");
            assert!(stream.preview().is_none());
        }
    }
    #[test]
    fn many_deltas_advance_once_and_a_closed_string_stays_closed() {
        let mut stream = Stream::default();
        stream.calls.insert(
            0,
            Fragment {
                name: "speak".into(),
                arguments: r#"{"text":""#.into(),
                ..Default::default()
            },
        );
        for i in 0..25_000 {
            stream.calls.get_mut(&0).unwrap().arguments.push('é');
            assert_eq!(stream.preview().unwrap().text.len(), 2 * (i + 1));
            assert_eq!(stream.preview.parsed, 9 + 2 * (i + 1));
        }
        stream
            .calls
            .get_mut(&0)
            .unwrap()
            .arguments
            .push_str(r#"","extra":"no"}"#);
        assert!(stream.preview().is_none());
        assert_eq!(stream.finish(|_, _| true).terminal(), Terminal::Invalid);
    }
}
