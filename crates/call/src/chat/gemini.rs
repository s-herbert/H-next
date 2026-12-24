//! Gemini GenerateContent for text and function calls. Stream events are
//! complete parts. A streamed-arguments extension isn't requested here.
use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct State {
    response: Option<String>,
}

impl Stream {
    pub fn gemini() -> Self {
        Self {
            format: Format::Gemini(State::default()),
            ..Self::default()
        }
    }
    pub fn gemini_json(bytes: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
        let mut s = Self::gemini();
        s.invalid = bytes.len() > MAX_RESPONSE
            || strict_json(bytes)
                .and_then(|row| s.gemini_event(row))
                .is_none();
        s.finish(accept)
    }
    pub(super) fn gemini_event(&mut self, v: Value) -> Option<()> {
        let Format::Gemini(state) = &mut self.format else {
            return None;
        };
        if !v["error"].is_null() {
            return None;
        }
        if let Some(id) = v["responseId"].as_str() {
            if id.is_empty() || state.response.as_deref().is_some_and(|x| x != id) {
                return None;
            }
            state.response = Some(id.to_owned());
        }
        if let Some(model) = v["modelVersion"].as_str() {
            if model.is_empty() || self.model.as_deref().is_some_and(|x| x != model) {
                return None;
            }
            self.model = Some(model.to_owned());
        }
        if let Some(usage) = v["usageMetadata"].as_object() {
            let counts = self
                .usage
                .get_or_insert_with(|| json!({}))
                .as_object_mut()?;
            for (k, value) in usage {
                if !value.is_null() {
                    counts.insert(k.clone(), value.clone());
                }
            }
        }
        if v["promptFeedback"]["blockReason"]
            .as_str()
            .is_some_and(|s| s != "BLOCK_REASON_UNSPECIFIED" && !s.is_empty())
        {
            self.refusal = true;
            self.finish = Some("content_filter".into());
            return Some(());
        }
        if v["candidates"].is_null() || v["candidates"].as_array()?.is_empty() {
            return v["usageMetadata"].is_object().then_some(());
        }
        let [c] = v["candidates"].as_array()?.as_slice() else {
            return None;
        };
        if self.finish.is_some() || c.get("index").is_some_and(|i| i.as_u64() != Some(0)) {
            return None;
        }
        if !c["content"].is_null() {
            let content = &c["content"];
            if !content["role"].is_null() && content["role"] != "model" {
                return None;
            }
            if !content["parts"].is_null() {
                for p in content["parts"].as_array()? {
                    self.gemini_part(p)?
                }
            }
        }
        if let Some(end) = c["finishReason"].as_str() {
            self.finish = match end {
                "STOP" => Some(
                    if self.calls.is_empty() {
                        "stop"
                    } else {
                        "tool_calls"
                    }
                    .into(),
                ),
                "MAX_TOKENS" => Some("length".into()),
                "SAFETY"
                | "RECITATION"
                | "BLOCKLIST"
                | "PROHIBITED_CONTENT"
                | "SPII"
                | "IMAGE_SAFETY"
                | "IMAGE_PROHIBITED_CONTENT" => Some("content_filter".into()),
                "FINISH_REASON_UNSPECIFIED" | "" => None,
                _ => return None,
            };
        }
        Some(())
    }
    fn gemini_part(&mut self, p: &Value) -> Option<()> {
        if self.private.blocks.len() >= 32_768 || !p.is_object() {
            return None;
        }
        let mut block = json!({});
        if let Some(sig) = p.get("thoughtSignature") {
            if sig.as_str()?.is_empty() {
                return None;
            }
            block["thoughtSignature"] = sig.clone();
        }
        let thought = p.get("thought").is_some_and(|v| v == true);
        if let Some(text) = p["text"].as_str() {
            if p.get("functionCall").is_some() {
                return None;
            }
            if thought {
                block["thought"] = json!(true);
            } else {
                self.text.push_str(text);
            }
            block["text"] = json!(text);
        } else if let Some(call) = p.get("functionCall") {
            if self.calls.len() >= 64
                || thought
                || !call["args"].is_object()
                || call.get("partialArgs").is_some()
                || call.get("willContinue").is_some_and(|b| b != false)
            {
                return None;
            }
            let index = self.calls.len() as u64;
            // Some GenerateContent models omit IDs. These IDs only join
            // the local transcript and are removed when echoing the part.
            let id = if let Some(id) = call.get("id") {
                id.as_str()?.to_owned()
            } else {
                block["_local"] = Value::Bool(true);
                format!("gemini_{index}")
            };
            self.calls.insert(
                index,
                Fragment {
                    id,
                    name: call["name"].as_str()?.to_owned(),
                    arguments: call["args"].to_string(),
                },
            );
            block["_call"] = Value::Bool(true);
        } else if p.get("thoughtSignature").is_none() {
            return None;
        }
        self.private.blocks.push(block);
        Some(())
    }
}
