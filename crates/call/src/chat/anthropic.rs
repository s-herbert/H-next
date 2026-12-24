//! Anthropic Messages. A content_block_stop seals a single proposal. Only
//! a matching message_delta and message_stop can release the batch.
use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct State {
    started: bool,
    next: u64,
    active: Option<Block>,
}

enum Block {
    Text(String),
    Call(u64),
    Thinking { content: String, signature: String },
    Redacted(String),
}

fn phase(reason: &str) -> Option<String> {
    Some(
        match reason {
            "end_turn" | "stop_sequence" => "stop",
            "tool_use" => "tool_calls",
            "refusal" => "content_filter",
            "max_tokens" | "model_context_window_exceeded" => "length",
            // Server-side execution and resumable pause events are not
            // client tool grants.
            _ => return None,
        }
        .into(),
    )
}

impl Stream {
    pub fn anthropic() -> Self {
        Self {
            format: Format::Messages(State::default()),
            ..Self::default()
        }
    }
    pub fn anthropic_json(bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        let mut s = Self::anthropic();
        if bytes.len() <= MAX_RESPONSE
            && let Some(row) = strict_json(bytes)
        {
            s.invalid = s.anthropic_message(&row).is_none();
        }
        s.finish(accept)
    }
    fn anthropic_message(&mut self, v: &Value) -> Option<()> {
        self.anthropic_start(v)?;
        for (i, block) in v["content"].as_array()?.iter().enumerate() {
            self.anthropic_block(i as u64, block, false)?;
            self.anthropic_seal(i as u64)?;
        }
        self.finish = Some(phase(v["stop_reason"].as_str()?)?);
        self.done = true;
        Some(())
    }
    fn anthropic_start(&mut self, v: &Value) -> Option<()> {
        let Format::Messages(state) = &mut self.format else {
            return None;
        };
        if state.started
            || v["type"] != "message"
            || v["role"] != "assistant"
            || !v["error"].is_null()
        {
            return None;
        }
        state.started = true;
        if let Some(model) = v["model"].as_str() {
            self.model = Some(model.into());
        }
        self.attribution(v)?;
        self.anthropic_usage(&v["usage"])
    }
    fn anthropic_usage(&mut self, v: &Value) -> Option<()> {
        if !v.is_null() {
            let data = self
                .usage
                .get_or_insert_with(|| json!({}))
                .as_object_mut()?;
            // Token counts on a message_delta are cumulative, not deltas.
            for (k, value) in v.as_object()? {
                if !value.is_null() {
                    data.insert(k.clone(), value.clone());
                }
            }
        }
        Some(())
    }
    fn anthropic_block(&mut self, i: u64, b: &Value, streaming: bool) -> Option<()> {
        let Format::Messages(state) = &mut self.format else {
            return None;
        };
        if !state.started
            || state.next != i
            || state.active.is_some()
            || self.finish.is_some()
            || i >= 512
        {
            return None;
        }
        state.active = Some(match b["type"].as_str()? {
            "text" => {
                let text = b["text"].as_str()?;
                self.text.push_str(text);
                Block::Text(text.to_owned())
            }
            "tool_use" => {
                let slot = self.calls.len() as u64;
                if slot >= 64 {
                    return None;
                }
                // In a stream, initial {} is a placeholder. Requiring a
                // complete JSON delta prevents a lost input widening a tool.
                let input = b["input"].as_object()?;
                if streaming && !input.is_empty() {
                    return None;
                }
                self.calls.insert(
                    slot,
                    Fragment {
                        name: b["name"].as_str()?.to_owned(),
                        id: b["id"].as_str()?.to_owned(),
                        arguments: if streaming {
                            String::new()
                        } else {
                            b["input"].to_string()
                        },
                    },
                );
                Block::Call(slot)
            }
            "thinking" => Block::Thinking {
                content: b["thinking"].as_str()?.into(),
                signature: b["signature"].as_str().unwrap_or_default().into(),
            },
            "redacted_thinking" => Block::Redacted(b["data"].as_str()?.into()),
            _ => return None,
        });
        Some(())
    }
    fn anthropic_delta(&mut self, i: u64, d: &Value) -> Option<()> {
        let Format::Messages(state) = &mut self.format else {
            return None;
        };
        if state.next != i {
            return None;
        }
        match (state.active.as_mut()?, d["type"].as_str()?) {
            (Block::Call(slot), "input_json_delta") => self
                .calls
                .get_mut(slot)?
                .arguments
                .push_str(d["partial_json"].as_str()?),
            (Block::Text(content), "text_delta") => {
                let delta = d["text"].as_str()?;
                content.push_str(delta);
                self.text.push_str(delta);
            }
            (Block::Thinking { content, signature }, "thinking_delta") if signature.is_empty() => {
                content.push_str(d["thinking"].as_str()?)
            }
            (Block::Thinking { signature, .. }, "signature_delta") => {
                signature.push_str(d["signature"].as_str()?)
            }
            _ => return None,
        }
        Some(())
    }
    fn anthropic_seal(&mut self, i: u64) -> Option<()> {
        let Format::Messages(state) = &mut self.format else {
            return None;
        };
        if state.next != i {
            return None;
        }
        let value = match state.active.take()? {
            Block::Call(_) => Value::Null,
            Block::Text(s) => json!({"type":"text","text":s}),
            Block::Thinking { content, signature } if !signature.is_empty() => {
                json!({"type":"thinking","thinking":content,"signature":signature})
            }
            Block::Redacted(data) if !data.is_empty() => {
                json!({"type":"redacted_thinking","data":data})
            }
            _ => return None,
        };
        self.private.blocks.push(value);
        state.next += 1;
        Some(())
    }
    pub(super) fn anthropic_event(&mut self, v: Value) -> Option<()> {
        if !v["error"].is_null() {
            return None;
        }
        match v["type"].as_str()? {
            "ping" => (),
            "message_start" => {
                let msg = &v["message"];
                if !msg["content"].as_array()?.is_empty() || !msg["stop_reason"].is_null() {
                    return None;
                }
                self.anthropic_start(msg)?;
            }
            "content_block_start" => {
                self.anthropic_block(v["index"].as_u64()?, &v["content_block"], true)?
            }
            "content_block_delta" => self.anthropic_delta(v["index"].as_u64()?, &v["delta"])?,
            "content_block_stop" if v["incomplete"] != true => {
                self.anthropic_seal(v["index"].as_u64()?)?
            }
            "message_delta" | "message_stop" => {
                let Format::Messages(state) = &self.format else {
                    return None;
                };
                if !state.started || state.active.is_some() {
                    return None;
                }
                self.anthropic_usage(&v["usage"])?;
                if v["type"] == "message_stop" {
                    self.finish.as_ref()?;
                    self.done = true;
                } else if !v["delta"]["stop_reason"].is_null() {
                    if self.finish.is_some() {
                        return None;
                    }
                    self.finish = Some(phase(v["delta"]["stop_reason"].as_str()?)?);
                }
            }
            _ => return None,
        }
        Some(())
    }
}
