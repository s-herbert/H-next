//! Responses events are independent of SSE vs WebSocket framing.
//! Only the authoritative completed output may create actionable calls.
use super::*;

#[derive(Default)]
pub(super) struct State {
    id: Option<String>,
    sequence: Option<u64>,
    items: BTreeMap<u64, Item>,
}
struct Item {
    id: String,
    kind: String,
    sealed: bool,
    done: bool,
    completed: bool,
    text: BTreeMap<u64, (String, bool)>,
}
impl State {
    // Reasoning items have output indices but aren't dialogue. Before a
    // terminal, an unknown earlier item might be an action. Never skip it.
    pub(super) fn first(&self) -> u64 {
        (0..)
            .take_while(|i| self.items.get(i).is_some_and(|m| m.kind == "reasoning"))
            .count() as u64
    }
    fn check(&mut self, v: &Value, kind: &str) -> Option<(u64, &mut Item)> {
        let i = v["output_index"].as_u64()?;
        let m = self.items.get_mut(&i)?;
        (m.id == v["item_id"].as_str()? && m.kind == kind && !m.done).then_some((i, m))
    }
}
impl Item {
    fn matches(&self, item: &Value) -> bool {
        item["id"] == self.id && item["type"] == self.kind
    }
    fn check_text(&self, item: &Value) -> Option<()> {
        for (&index, (prefix, finished)) in &self.text {
            let part = &item["content"][index as usize];
            let full = part["text"].as_str()?;
            if part["type"] != "output_text"
                || !full.starts_with(prefix)
                || (*finished && full != prefix)
            {
                return None;
            }
        }
        Some(())
    }
}
fn reconcile<'a>(f: &Fragment, item: &'a Value, sealed: bool) -> Option<&'a str> {
    if item["name"] != f.name || item["call_id"] != f.id {
        return None;
    }
    let full = item["arguments"].as_str()?;
    if !full.starts_with(&f.arguments) || (sealed && full != f.arguments) {
        return None;
    }
    Some(full)
}

fn has_refusal(item: &Value) -> bool {
    item["type"] == "message"
        && item["content"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|p| p["type"] == "refusal"))
}

impl Stream {
    pub fn responses() -> Self {
        Self {
            format: Format::Responses(State::default()),
            ..Self::default()
        }
    }
    pub fn responses_json(bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        let mut s = Self::responses();
        if bytes.len() <= MAX_RESPONSE
            && let Some(v) = strict_json(bytes)
        {
            let terminal = match v["status"].as_str() {
                Some("completed") => "response.completed",
                Some("incomplete") => "response.incomplete",
                _ => "response.failed",
            };
            s.invalid = s.output(terminal, &v).is_none();
        }
        s.finish(accept)
    }
    pub fn response_frame(&mut self, bytes: &[u8]) {
        self.bytes = self.bytes.saturating_add(bytes.len());
        if self.invalid
            || self.done
            || !matches!(self.format, Format::Responses(_))
            || self.bytes > MAX_RESPONSE
            || strict_json(bytes).and_then(|v| self.event(v)).is_none()
        {
            self.invalid = true;
        }
    }
    pub fn response_terminal(&self) -> bool {
        self.done || self.invalid
    }
    fn identity(&mut self, v: &Value) -> Option<()> {
        self.attribution(v)?;
        let Format::Responses(state) = &mut self.format else {
            return None;
        };
        let id = v["id"].as_str()?;
        if id.is_empty() || state.id.as_ref().is_some_and(|old| old != id) {
            return None;
        }
        state.id = Some(id.into());
        if let Some(model) = v["model"].as_str() {
            if self.model.as_ref().is_some_and(|m| m != model) {
                return None;
            }
            self.model = Some(model.into());
        }
        if v["usage"].is_object() {
            self.usage = Some(v["usage"].clone());
        }
        Some(())
    }
    pub(super) fn event(&mut self, v: Value) -> Option<()> {
        let Format::Responses(state) = &mut self.format else {
            return None;
        };
        if !v["sequence_number"].is_null() {
            let i = v["sequence_number"].as_u64()?;
            if state.sequence.is_some_and(|s| i <= s) {
                return None;
            }
            state.sequence = Some(i);
        }
        let kind = v["type"].as_str()?;
        match kind {
            "response.created" | "response.in_progress" => {
                self.identity(&v["response"])?;
                self.refusal |= v["response"]["output"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(has_refusal));
            }
            "response.output_item.added" => {
                let i = v["output_index"].as_u64()?;
                let item = &v["item"];
                let id = item["id"].as_str()?;
                let ty = item["type"].as_str()?;
                if i >= 512
                    || id.trim().is_empty()
                    || state.items.contains_key(&i)
                    || state.items.values().any(|m| m.id == id)
                {
                    return None;
                }
                match ty {
                    "function_call" => {
                        if self.calls.len() >= 64 {
                            return None;
                        }
                        self.calls.insert(
                            i,
                            Fragment {
                                id: item["call_id"].as_str()?.to_owned(),
                                name: item["name"].as_str()?.to_owned(),
                                arguments: match item.get("arguments") {
                                    None => String::new(),
                                    Some(a) => a.as_str()?.to_owned(),
                                },
                            },
                        );
                    }
                    "reasoning" => (),
                    "message" if item["role"] == "assistant" => self.refusal |= has_refusal(item),
                    _ => return None,
                }
                state.items.insert(
                    i,
                    Item {
                        id: id.to_owned(),
                        kind: ty.to_owned(),
                        done: false,
                        sealed: false,
                        completed: false,
                        text: BTreeMap::new(),
                    },
                );
            }
            "response.output_text.delta" | "response.output_text.done" => {
                let (_, m) = state.check(&v, "message")?;
                let index = v["content_index"].as_u64()?;
                if index >= 4096 {
                    return None;
                }
                let (text, finished) = m.text.entry(index).or_default();
                if *finished {
                    return None;
                }
                let delta = if kind == "response.output_text.done" {
                    *finished = true;
                    v["text"].as_str()?.strip_prefix(text.as_str())?
                } else {
                    v["delta"].as_str()?
                };
                self.text.push_str(delta);
                text.push_str(delta);
            }
            "response.function_call_arguments.delta" | "response.function_call_arguments.done" => {
                let (i, m) = state.check(&v, "function_call")?;
                if m.sealed {
                    return None;
                }
                let f = self.calls.get_mut(&i)?;
                if kind == "response.function_call_arguments.done" {
                    let full = v["arguments"].as_str()?;
                    if !full.starts_with(&f.arguments)
                        || (!v["name"].is_null() && v["name"] != f.name)
                    {
                        return None;
                    }
                    f.arguments = full.to_owned();
                    m.sealed = true;
                } else {
                    f.arguments.push_str(v["delta"].as_str()?);
                }
            }
            "response.output_item.done" => {
                let i = v["output_index"].as_u64()?;
                let m = state.items.get_mut(&i)?;
                let item = &v["item"];
                if m.done || !m.matches(item) {
                    return None;
                }
                if m.kind == "function_call" {
                    let f = self.calls.get_mut(&i)?;
                    f.arguments = reconcile(f, item, m.sealed)?.to_owned();
                    m.sealed = true;
                }
                if m.kind == "message" {
                    self.refusal |= has_refusal(item);
                    m.check_text(item)?
                }
                m.done = true;
                m.completed = item["status"].is_null() || item["status"] == "completed";
            }
            "response.refusal.delta" | "response.refusal.done" => self.refusal = true,
            "response.content_part.added" | "response.content_part.done" => {
                self.refusal |= v["part"]["type"] == "refusal";
            }
            "response.completed" | "response.incomplete" | "response.failed" => {
                return self.output(kind, &v["response"]);
            }
            "error" => return None,
            _ => (),
        }
        Some(())
    }
    fn output(&mut self, kind: &str, v: &Value) -> Option<()> {
        self.identity(v)?;
        let complete = kind == "response.completed"
            && v["status"] == "completed"
            && v["error"].is_null()
            && v["incomplete_details"].is_null();
        // A final snapshot may omit a refusal already observed on the wire.
        // Keep its usage, but never adopt replacement dialogue or calls.
        if complete && self.refusal {
            self.done = true;
            return Some(());
        }
        if !complete {
            // Preserve a full final snapshot on nonstream failure too. A failed
            // envelope can *never* authorize an effect, even with valid calls.
            let end = match (kind, v["status"].as_str()) {
                ("response.incomplete", Some("incomplete")) => {
                    match v["incomplete_details"]["reason"].as_str()? {
                        "max_output_tokens" => "length",
                        "content_filter" => "content_filter",
                        _ => return None,
                    }
                }
                ("response.failed", Some("failed")) => "failed",
                _ => return None,
            };
            self.finish = Some(end.to_owned());
            self.done = true;
            if v["output"].is_null() || v["output"].as_array()?.is_empty() {
                return Some(());
            }
        }
        let mut text = String::new();
        let Format::Responses(state) = &mut self.format else {
            return None;
        };
        let mut calls = BTreeMap::new();
        let mut missing = false;
        let mut seen = HashSet::new();
        let output = v["output"].as_array()?;
        if output.len() > 512 || state.items.keys().any(|&k| k >= output.len() as u64) {
            return None;
        }
        for (index, item) in output.iter().enumerate() {
            let i = index as u64;
            let prior = state.items.get(&i);
            if let Some(m) = prior {
                if !m.matches(item) || (complete && m.done && !m.completed) {
                    return None;
                }
                m.check_text(item)?;
            }
            if let Some(id) = item["id"].as_str()
                && (id.trim().is_empty() || !seen.insert(id))
            {
                return None;
            }
            if complete && !item["status"].is_null() && item["status"] != "completed" {
                return None;
            }
            match item["type"].as_str()? {
                "message" if item["role"] == "assistant" => {
                    for part in item["content"].as_array()? {
                        match part["type"].as_str()? {
                            "output_text" => text.push_str(part["text"].as_str()?),
                            "refusal" => self.refusal = true,
                            _ => return None,
                        }
                    }
                }
                "reasoning" => {
                    // Stateless Responses chains require the original encrypted
                    // items in order. Do not forward arbitrary envelope fields.
                    if let (Some(id), Some(content)) =
                        (item["id"].as_str(), item["encrypted_content"].as_str())
                        && !content.is_empty()
                        && !id.is_empty()
                    {
                        let mut entry = serde_json::json!({"type":"reasoning","id":id,"encrypted_content":content,"summary":[]});
                        if !item["summary"].is_null() {
                            for part in item["summary"].as_array()? {
                                if part["type"] != "summary_text" || !part["text"].is_string() {
                                    return None;
                                }
                            }
                            entry["summary"] = item["summary"].clone();
                        }
                        self.private.reasoning.push((calls.len(), entry));
                    } else {
                        missing = true;
                    }
                }
                "function_call" => {
                    if calls.len() >= 64 {
                        return None;
                    }
                    let f = Fragment {
                        id: item["call_id"].as_str()?.into(),
                        name: item["name"].as_str()?.into(),
                        arguments: item["arguments"].as_str()?.into(),
                    };
                    if let Some(old) = self.calls.get(&i) {
                        reconcile(old, item, prior?.sealed)?;
                    }
                    calls.insert(i, f);
                }
                _ => return None,
            }
        }
        if !text.starts_with(&self.text) || self.calls.keys().any(|i| !calls.contains_key(i)) {
            return None;
        }
        self.text = text;
        self.calls = calls
            .into_values()
            .enumerate()
            .map(|(i, c)| (i as u64, c))
            .collect();
        state.items.clear(); // Calls now have a compact index.
        if !complete {
            return Some(());
        }
        if missing && !self.calls.is_empty() {
            return None;
        }
        self.finish = Some(
            if self.calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            }
            .into(),
        );
        self.done = true;
        Some(())
    }
}
