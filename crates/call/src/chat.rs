//! Chat Completions response adapter. Keep framing and tool authorization
//! separate. Partial content remains available even after an invalid terminal.
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal {
    Complete,
    Calls,
    Length,
    Refused,
    Interrupted,
    Invalid,
    Transport,
    Timeout,
    Provider,
}

/// Only the live attempt can take these fields. Never serialize or log them.
#[derive(Default)]
pub(crate) struct Private {
    pub reasoning_content: String,
    pub router: Vec<Value>,
    pub reasoning: Vec<(usize, Value)>,
    // Whitelisted provider blocks for continuation of one request only.
    // Null slots are replaced with the validated, paired tool call.
    pub blocks: Vec<Value>,
}
impl std::fmt::Debug for Private {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<private continuation>")
    }
}
#[derive(Debug)]
pub struct Response {
    first: u64,
    pub(crate) private: Private,
    pub(crate) text: String,
    pub(crate) model: Option<String>,
    pub(crate) usage: Option<Value>,
    pub(crate) provider: Option<String>,
    pub(crate) terminal: Terminal,
    pub(crate) calls: Vec<Call>,
    pub(crate) fragments: BTreeMap<u64, Fragment>,
}
impl Response {
    /// Metadata only. An HTTP rejection can include a bill, request echoes,
    /// diagnostic text or even a complete-looking tool call. No part of the
    /// body becomes displayable dialogue or authorizes a step.
    pub fn http_failure(bytes: &[u8]) -> Self {
        let mut stream = Stream::default();
        if bytes.len() <= 64 * 1024
            && let Some(row) = strict_json(bytes)
        {
            stream.failure_metadata(&row);
        }
        let mut rejected = stream.abort(false);
        rejected.terminal = Terminal::Provider;
        rejected
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn failed_dialogue(&self) -> Option<String> {
        if !self.text.trim().is_empty()
            || matches!(
                self.terminal,
                Terminal::Refused | Terminal::Complete | Terminal::Calls
            )
        {
            return None;
        }
        self.fragments
            .get(&self.first)
            .filter(|f| f.name == "speak")
            .and_then(|f| f.dialogue())
    }
    pub fn require_ordered(&mut self) {
        if self.terminal == Terminal::Complete {
            self.terminal = Terminal::Invalid;
        }
    }
    pub fn reject(mut self) -> Self {
        self.text.clear();
        self.calls.clear();
        self.fragments.clear();
        self.terminal = Terminal::Refused;
        self
    }
    pub fn terminal(&self) -> Terminal {
        self.terminal
    }
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }
}
#[derive(Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fragment {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Default)]
pub struct Stream {
    preview: preview::Preview,
    private: Private,
    format: Format,
    line: Vec<u8>,
    data: Vec<u8>,
    bytes: usize,
    done: bool,
    invalid: bool,
    refusal: bool,
    finish: Option<String>,
    chat_id: Option<String>,
    text: String,
    model: Option<String>,
    usage: Option<Value>,
    provider: Option<String>,
    calls: BTreeMap<u64, Fragment>,
}
#[derive(Default)]
enum Format {
    #[default]
    Chat,
    OpenRouter,
    Responses(responses::State),
    Messages(anthropic::State),
    Gemini(gemini::State),
    Cancelled(u64),
}
const MAX_RESPONSE: usize = 16 * 1024 * 1024;

impl Stream {
    pub fn openrouter() -> Self {
        Self {
            format: Format::OpenRouter,
            ..Default::default()
        }
    }
    /// A whole JSON response may already be in the receive queue when
    /// Stop or Steer cuts a request. Retain its record, never its grants.
    pub fn cancelled_json(response: Response) -> Self {
        Self {
            invalid: true,
            // An interrupted Responses stream may have reasoning at slot
            // zero. Stop must use the same leading item as the live preview,
            // even if the terminal was waiting for a database retry.
            format: Format::Cancelled(response.first),
            text: response.text,
            calls: response.fragments,
            usage: response.usage,
            model: response.model,
            provider: response.provider,
            ..Self::default()
        }
    }
    pub fn fragments(&self) -> &BTreeMap<u64, Fragment> {
        &self.calls
    }
    fn first(&self) -> u64 {
        match &self.format {
            Format::Responses(s) => s.first(),
            Format::Cancelled(first) => *first,
            _ => 0,
        }
    }
    /// Only a leading speak may be on stage. Preserve all other proposals
    /// for inspection. Never use this preview to validate or authorize a call.
    pub fn dialogue(&self) -> String {
        if self.text.trim().is_empty()
            && let Some(f) = self.calls.get(&self.first())
            && f.name == "speak"
        {
            return f.dialogue().unwrap_or_default();
        }
        self.text.clone()
    }
    pub fn partial(&self) -> &str {
        &self.text
    }
    pub fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }
    fn attribution(&mut self, row: &Value) -> Option<()> {
        if let Some(who) = row["provider"].as_str() {
            if who.trim().is_empty()
                || who.len() > 256
                || self.provider.as_deref().is_some_and(|old| old != who)
            {
                return None;
            }
            self.provider = Some(who.into());
        }
        Some(())
    }
    pub fn usage(&self) -> Option<&Value> {
        self.usage.as_ref()
    }
    pub fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        self.bytes = self.bytes.saturating_add(bytes.len());
        if self.bytes > MAX_RESPONSE {
            self.invalid = true
        }
        for &byte in bytes {
            if self.invalid {
                break;
            }
            if byte == b'\n' {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                if self.line.is_empty() && !self.data.is_empty() {
                    if self.done {
                        self.invalid = true;
                        break;
                    }
                    if self.data == b"[DONE]"
                        && matches!(self.format, Format::Chat | Format::OpenRouter)
                    {
                        self.done = true
                    } else {
                        let row = strict_json(&self.data);
                        if row
                            .and_then(|v| match &self.format {
                                Format::Responses(_) => self.event(v),
                                Format::Messages(_) => self.anthropic_event(v),
                                Format::Gemini(_) => self.gemini_event(v),
                                Format::Chat | Format::OpenRouter => self.consume(v, true),
                                Format::Cancelled(_) => None,
                            })
                            .is_none()
                        {
                            self.invalid = true
                        }
                    }
                    self.data.clear();
                } else if let Some(data) = self.line.strip_prefix(b"data:") {
                    if !self.data.is_empty() {
                        self.data.push(b'\n')
                    }
                    self.data.extend(data.strip_prefix(b" ").unwrap_or(data));
                }
                self.line.clear();
            } else {
                self.line.push(byte)
            }
        }
    }
    fn failure_metadata(&mut self, row: &Value) {
        // Never serialize error messages, headers or arbitrary nested fields.
        let label = |key: &str| {
            row[key]
                .as_str()
                .filter(|s| {
                    s.len() <= 256
                        && !s.is_empty()
                        && s.bytes().all(|b| {
                            b.is_ascii_alphanumeric()
                                || matches!(b, b'.' | b'_' | b'-' | b'/' | b':')
                        })
                })
                .map(str::to_owned)
        };
        if self.provider.is_none() {
            self.provider = label("provider");
        }
        if self.model.is_none() {
            self.model = label("model").or_else(|| label("modelVersion"));
        }
        let raw = if row["usage"].is_object() {
            &row["usage"]
        } else {
            &row["usageMetadata"]
        };
        let mut usage = serde_json::Map::new();
        for field in [
            "cost",
            "prompt_tokens",
            "completion_tokens",
            "total_tokens",
            "input_tokens",
            "output_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "prompt_cache_hit_tokens",
            "promptTokenCount",
            "candidatesTokenCount",
            "thoughtsTokenCount",
            "toolUsePromptTokenCount",
            "totalTokenCount",
            "cachedContentTokenCount",
        ] {
            if raw[field].is_number() {
                usage.insert(field.into(), raw[field].clone());
            }
        }
        for (key, count) in [
            ("prompt_tokens_details", "cached_tokens"),
            ("input_tokens_details", "cached_tokens"),
            ("completion_tokens_details", "reasoning_tokens"),
            ("output_tokens_details", "reasoning_tokens"),
        ] {
            if let Some(n) = raw[key][count].as_u64() {
                usage.insert(key.into(), serde_json::json!({(count):n}));
            }
        }
        if !usage.is_empty() {
            if let Some(Value::Object(previous)) = &mut self.usage {
                previous.extend(usage);
            } else {
                self.usage = Some(Value::Object(usage));
            }
        }
    }
    fn consume(&mut self, row: Value, streaming: bool) -> Option<()> {
        // Local Chat endpoints can omit the completion ID. When supplied,
        // a terminal or usage chunk must belong to the same completion.
        if !row["id"].is_null() {
            let id = row["id"].as_str()?;
            if id.trim().is_empty() || self.chat_id.as_deref().is_some_and(|old| old != id) {
                return None;
            }
            self.chat_id.get_or_insert_with(|| id.to_owned());
        }
        // A provider failure can be followed by a separate billing chunk.
        // Only merge safe receipt fields from the failure onward.
        if self.finish.as_deref() == Some("failed")
            || !row["error"].is_null()
            || !row["choices"][0]["error"].is_null()
            || matches!(
                row["choices"][0]["finish_reason"].as_str(),
                Some("error" | "failed" | "network_error")
            )
        {
            self.failure_metadata(&row);
            self.finish = Some("failed".into());
            return Some(());
        }
        self.attribution(&row)?;
        if let Some(model) = row["model"].as_str() {
            if self.model.as_ref().is_some_and(|m| m != model) {
                return None;
            }
            self.model = Some(model.into());
        }
        if row["usage"].is_object() {
            self.usage = Some(row["usage"].clone())
        }
        let choices = row["choices"].as_array()?;
        if choices.is_empty() && streaming && row["usage"].is_object() {
            return Some(());
        }
        if choices.len() != 1 || self.finish.is_some() {
            return None;
        }
        let c = &choices[0];
        if let Some(index) = c.get("index")
            && index.as_u64() != Some(0)
        {
            return None;
        }
        let delta = &c[if streaming { "delta" } else { "message" }];
        if !delta.is_object() || (!delta["role"].is_null() && delta["role"] != "assistant") {
            return None;
        }
        if !delta["refusal"].is_null() {
            self.refusal = true
        }
        if !delta["content"].is_null() {
            self.text.push_str(delta["content"].as_str()?)
        }
        if !delta["reasoning_content"].is_null() {
            self.private
                .reasoning_content
                .push_str(delta["reasoning_content"].as_str()?);
        }
        if matches!(self.format, Format::OpenRouter) && !delta["reasoning_details"].is_null() {
            // OpenRouter requires the original ordered sequence including
            // opaque provider signatures. Only the immediate tool loop
            // can borrow it. Never treat it as dialogue or tool input.
            for item in delta["reasoning_details"].as_array()? {
                if !matches!(
                    item["type"].as_str(),
                    Some("reasoning.encrypted" | "reasoning.summary" | "reasoning.text")
                ) || self.private.router.len() >= 65536
                {
                    return None;
                }
                self.private.router.push(item.clone());
            }
        }
        if !delta["function_call"].is_null() {
            return None;
        }
        if !delta["tool_calls"].is_null() {
            for (i, t) in delta["tool_calls"].as_array()?.iter().enumerate() {
                let index = if streaming {
                    t["index"].as_u64()?
                } else {
                    i as u64
                };
                if index >= 64 || (!t["type"].is_null() && t["type"] != "function") {
                    return None;
                }
                let f = self.calls.entry(index).or_default();
                if !t["id"].is_null() {
                    if !f.id.is_empty() {
                        return None;
                    }
                    f.id = t["id"].as_str()?.to_owned();
                }
                let fun = &t["function"];
                if !fun.is_object() {
                    return None;
                }
                if !fun["name"].is_null() {
                    if !f.name.is_empty() {
                        return None;
                    }
                    f.name = fun["name"].as_str()?.to_owned();
                }
                if !fun["arguments"].is_null() {
                    f.arguments.push_str(fun["arguments"].as_str()?)
                }
            }
        }
        if !c["finish_reason"].is_null() {
            self.finish = Some(c["finish_reason"].as_str()?.into())
        }
        Some(())
    }
    fn validate(&self, accept: impl Fn(&str, &Value) -> bool) -> Option<Vec<Call>> {
        let mut ids = HashSet::new();
        let mut calls = vec![];
        for (i, (&index, f)) in self.calls.iter().enumerate() {
            if index != i as u64
                || f.id.trim().is_empty()
                || f.name.trim().is_empty()
                || !ids.insert(&f.id)
            {
                return None;
            }
            let args = strict_json(f.arguments.as_bytes())?;
            if !args.is_object() || !accept(&f.name, &args) {
                return None;
            }
            calls.push(Call {
                id: f.id.clone(),
                name: f.name.clone(),
                args,
            });
        }
        Some(calls)
    }
    /// The callback checks the entire call against the frozen tool schema.
    /// No partial subset is eligible if even one call is invalid.
    pub fn finish(mut self, accept: impl Fn(&str, &Value) -> bool) -> Response {
        if matches!(self.format, Format::Gemini(_)) && self.finish.is_some() {
            // GenerateContent can send an additional usage-only event.
            // HTTP completion after a finishReason seals the batch.
            self.done = true;
        }
        let mut calls = vec![];
        let terminal = if self.finish.as_deref() == Some("failed")
            && matches!(self.format, Format::Chat | Format::OpenRouter)
        {
            Terminal::Provider
        } else if self.invalid || !self.done || !self.data.is_empty() || !self.line.is_empty() {
            Terminal::Invalid
        } else if self.refusal {
            Terminal::Refused
        } else {
            match self.finish.as_deref() {
                Some("stop") if self.calls.is_empty() => Terminal::Complete,
                Some("length" | "model_context_window_exceeded") => Terminal::Length,
                Some("failed") => Terminal::Provider,
                Some("content_filter" | "sensitive") => Terminal::Refused,
                Some("tool_calls") if !self.calls.is_empty() => {
                    if let Some(valid) = self.validate(accept) {
                        calls = valid;
                        Terminal::Calls
                    } else {
                        Terminal::Invalid
                    }
                }
                _ => Terminal::Invalid,
            }
        };
        Response {
            first: self.first(),
            private: self.private,
            fragments: self.calls,
            text: self.text,
            model: self.model,
            usage: self.usage,
            provider: self.provider,
            terminal,
            calls,
        }
    }
    pub fn timed_out(self) -> Response {
        let mut r = self.abort(false);
        r.terminal = Terminal::Timeout;
        r
    }
    pub fn abort(self, cancelled: bool) -> Response {
        Response {
            first: self.first(),
            private: self.private,
            fragments: self.calls,
            text: self.text,
            model: self.model,
            usage: self.usage,
            provider: self.provider,
            calls: vec![],
            terminal: if cancelled {
                Terminal::Interrupted
            } else {
                Terminal::Transport
            },
        }
    }
    pub fn complete(bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        Self::default().chat_json(bytes, accept)
    }
    pub fn openrouter_json(bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        Self::openrouter().chat_json(bytes, accept)
    }
    fn chat_json(mut self, bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        let s = &mut self;
        if bytes.len() <= MAX_RESPONSE
            && strict_json(bytes)
                .and_then(|v| s.consume(v, false))
                .is_some()
        {
            s.done = true
        }
        self.finish(accept)
    }
}

/// serde_json::Value accepts duplicate keys by retaining the last value.
/// Reject ambiguity before interpreting either the envelope or nested arguments.
pub fn strict_json(bytes: &[u8]) -> Option<Value> {
    use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
    struct Unique(Value);
    struct Read;
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(Read)
        }
    }
    impl<'de> Visitor<'de> for Read {
        type Value = Unique;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON with unique keys")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Unique, M::Error> {
            let mut out = serde_json::Map::new();
            while let Some(k) = map.next_key::<String>()? {
                if out.contains_key(&k) {
                    return Err(de::Error::custom("duplicate key"));
                }
                out.insert(k, map.next_value::<Unique>()?.0);
            }
            Ok(Unique(Value::Object(out)))
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Unique, S::Error> {
            let mut out = vec![];
            while let Some(v) = seq.next_element::<Unique>()? {
                out.push(v.0);
            }
            Ok(Unique(Value::Array(out)))
        }
        fn visit_str<E>(self, v: &str) -> Result<Unique, E> {
            Ok(Unique(v.into()))
        }
        fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
            Ok(Unique(v.into()))
        }
        fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
            Ok(Unique(v.into()))
        }
        fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
            Ok(Unique(v.into()))
        }
        fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
            Ok(Unique(v.into()))
        }
        fn visit_unit<E>(self) -> Result<Unique, E> {
            Ok(Unique(Value::Null))
        }
    }
    serde_json::from_slice::<Unique>(bytes).ok().map(|v| v.0)
}

mod anthropic;
mod gemini;
mod preview;
mod responses;
