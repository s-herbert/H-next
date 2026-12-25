//! Provider-specific content blocks are created only after checking the
//! destination. Opaque chain state isn't part of the durable transcript.
use super::*;
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// A provider can return ordinary dialogue interleaved with signed
/// thinking and calls. Its original text blocks cannot outrank a steer.
/// Keep matching fragments in place and splice in the displayed remainder
/// at the first differing fragment (e.g. a normalized caption).
pub(super) fn limit_dialogue(blocks: &mut Vec<Value>, mut shown: &str) {
    blocks.retain_mut(|block| {
        if block["thought"] == true {
            return true;
        }
        let Some(Value::String(text)) = block.get_mut("text") else {
            return true;
        };
        if let Some(rest) = shown.strip_prefix(text.as_str()) {
            shown = rest;
            return true;
        }
        if !shown.is_empty() {
            shown.clone_into(text);
            shown = "";
            return true;
        }
        // A Gemini signature may occupy a part of its own. Retain its
        // original position even when none of this part was presented.
        if block.get("thoughtSignature").is_some() {
            block.as_object_mut().unwrap().remove("text");
            return true;
        }
        false
    });
}

fn data(part: &Value) -> Result<(&str, &str)> {
    let invalid = || Error::Invalid("Invalid attached data");
    let uri = part[part["type"].as_str().ok_or_else(invalid)?]["url"]
        .as_str()
        .ok_or_else(invalid)?;
    uri.strip_prefix("data:")
        .and_then(|s| s.split_once(";base64,"))
        .ok_or_else(invalid)
}
fn arguments(call: &Value) -> Result<Value> {
    let f = &call["function"];
    f["arguments"]
        .as_str()
        .and_then(|s| crate::chat::strict_json(s.as_bytes()))
        .filter(Value::is_object)
        .ok_or(Error::Invalid("Invalid historical arguments"))
}
fn anthropic_id(raw: &str, used: &mut HashSet<String>) -> String {
    if !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && used.insert(raw.to_owned())
    {
        return raw.into();
    }
    let mut i = used.len();
    loop {
        let id = format!("toolu_local_{i}");
        if used.insert(id.clone()) {
            return id;
        }
        i += 1;
    }
}
fn merge(output: &mut Vec<Value>, key: &str, role: &str, mut parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = output.last_mut().filter(|v| v["role"] == role)
        && let Some(existing) = last[key].as_array_mut()
    {
        existing.append(&mut parts);
    } else {
        output.push(json!({"role":role,(key):parts}));
    }
}

/// H's last two user turns and last two completed runs of tool results.
/// Select before role merging so late system prompts, inserted observations
/// and assistant thinking do not move the anchors. Count visible UTF-16
/// units as H does, skipping base64 data. This is a heuristic, not billing.
fn cache_marks(rows: &[Value]) -> Vec<usize> {
    let mut marks = Vec::with_capacity(4);
    let (mut user, mut tool) = (0, 0);
    for (i, m) in rows.iter().enumerate().rev() {
        if user == 2 && tool == 2 {
            break;
        }
        if user < 2 && m["role"] == "user" {
            user += 1;
            marks.push(i);
        } else if tool < 2
            && m["role"] == "tool"
            && rows.get(i + 1).is_none_or(|next| next["role"] != "tool")
        {
            tool += 1;
            marks.push(i);
        }
    }
    if let Some(last) = marks.first() {
        let mut length = 0;
        for row in &rows[..=*last] {
            match &row["content"] {
                Value::String(s) => length += s.encode_utf16().count(),
                Value::Array(parts) => {
                    length += parts
                        .iter()
                        .filter_map(|part| part["text"].as_str())
                        .map(|s| s.encode_utf16().count())
                        .sum::<usize>()
                }
                _ => (),
            }
            if length >= 8000 {
                return marks;
            }
        }
    }
    Vec::new()
}

fn mark_cache(block: &mut Value) {
    block["cache_control"] = json!({"type":"ephemeral"});
}

impl Attempt {
    /// Leading system blocks remain separate. Preserve the position of
    /// later instructions, like H's ClaudeProvider.normalizeSystemMessages.
    pub fn anthropic_input(&self, actual: &Route) -> Result<Value> {
        if actual.protocol != "anthropic" {
            return Err(Error::Invalid("Expected Anthropic Messages"));
        }
        let mut system = vec![];
        let mut messages = vec![];
        let mut used = HashSet::new();
        let mut pending = HashMap::<String, String>::new();
        let rows = self.messages(actual, false)?;
        let marks = if self.generation().anthropic_cache {
            cache_marks(&rows[..rows.len() - usize::from(self.observation.is_some())])
        } else {
            Vec::new()
        };
        for (i, m) in rows.into_iter().enumerate() {
            let text = m["content"].as_str().unwrap_or_default();
            if m["role"] == "system" && messages.is_empty() {
                if !text.trim().is_empty() {
                    system.push(json!({"type":"text","text":text}))
                }
                continue;
            }
            if m["role"] == "tool" {
                let id = pending
                    .remove(m["tool_call_id"].as_str().unwrap_or_default())
                    .ok_or(Error::Invalid("Missing original tool call"))?;
                let outcome = crate::chat::strict_json(text.as_bytes())
                    .ok_or(Error::Invalid("Invalid tool outcome"))?;
                let failed = !matches!(outcome["status"].as_str(), Some("presented" | "confirmed"));
                let mut result =
                    json!({"type":"tool_result","tool_use_id":id,"content":text,"is_error":failed});
                if marks.contains(&i) {
                    mark_cache(&mut result);
                }
                merge(&mut messages, "content", "user", vec![result]);
                continue;
            }
            if !pending.is_empty() {
                return Err(Error::Invalid("Missing tool result"));
            }
            let assistant = m["role"] == "assistant";
            let mut blocks = vec![];
            if let Some(items) = m["content"].as_array() {
                for item in items {
                    match item["type"].as_str() {
                        Some("image_url") => {
                            let (mime, bytes) = data(item)?;
                            blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":bytes}}));
                        }
                        Some("text") => blocks.push(item.clone()),
                        _ => {
                            return Err(Error::Invalid(
                                "Anthropic Messages needs a still image. This conversation includes a video.",
                            ));
                        }
                    }
                }
            }
            let mut calls = vec![];
            for call in m["tool_calls"].as_array().into_iter().flatten() {
                let raw = call["id"]
                    .as_str()
                    .ok_or(Error::Invalid("Missing tool ID"))?;
                let id = anthropic_id(raw, &mut used);
                calls.push(json!({"type":"tool_use","id":id,"name":call["function"]["name"],"input":arguments(call)?}));
                pending.insert(raw.to_owned(), id);
            }
            if let Some(native) = m["_private"].as_array() {
                let mut it = calls.into_iter();
                let invalid = || Error::Invalid("Incompatible private block order");
                for item in native {
                    if item.is_null() {
                        blocks.push(it.next().ok_or_else(invalid)?)
                    } else if item["type"] != "text"
                        || item["text"].as_str().is_some_and(|s| !s.is_empty())
                    {
                        blocks.push(item.clone())
                    }
                }
                if it.next().is_some() {
                    return Err(invalid());
                }
            } else {
                if !text.trim().is_empty() {
                    blocks.push(json!({"type":"text","text":text}))
                }
                blocks.extend(calls);
            }
            if marks.contains(&i)
                && let Some(end) = blocks.last_mut()
            {
                mark_cache(end);
            }
            merge(
                &mut messages,
                "content",
                if assistant { "assistant" } else { "user" },
                blocks,
            );
        }
        if !pending.is_empty() {
            return Err(Error::Invalid("Missing tool result"));
        }
        if messages.is_empty() {
            return Err(Error::Invalid(
                "Anthropic Messages needs at least one conversation message",
            ));
        }
        let mut body = json!({"model":actual.model,"messages":messages});
        if !system.is_empty() {
            body["system"] = Value::Array(system)
        }
        Ok(body)
    }
}

impl Attempt {
    pub fn gemini_input(&self, actual: &Route) -> Result<Value> {
        if actual.protocol != "gemini" {
            return Err(Error::Invalid("Expected Gemini GenerateContent"));
        }
        let mut system = vec![];
        let mut contents = vec![];
        let mut pending = HashMap::<String, (String, bool)>::new();
        let mut messages = self.messages(actual, false)?.into_iter().peekable();
        while let Some(m) = messages.next() {
            let text = m["content"].as_str().unwrap_or_default();
            if m["role"] == "system" && contents.is_empty() && messages.peek().is_some() {
                if !text.trim().is_empty() {
                    system.push(json!({"text":text}))
                }
                continue;
            }
            if m["role"] == "tool" {
                let id = m["tool_call_id"].as_str().unwrap_or_default();
                let (name, local) = pending
                    .remove(id)
                    .ok_or(Error::Invalid("Missing Gemini call"))?;
                let response = crate::chat::strict_json(text.as_bytes())
                    .ok_or(Error::Invalid("Invalid Gemini result"))?;
                let mut result = json!({"name":name,"response":response});
                if !local {
                    result["id"] = json!(id)
                }
                merge(
                    &mut contents,
                    "parts",
                    "user",
                    vec![json!({"functionResponse":result})],
                );
                continue;
            }
            if !pending.is_empty() {
                return Err(Error::Invalid("Missing Gemini result"));
            }
            let model = m["role"] == "assistant";
            let mut parts = vec![];
            if let Some(items) = m["content"].as_array() {
                for item in items {
                    match item["type"].as_str() {
                        Some("text") => parts.push(json!({"text":item["text"]})),
                        Some("image_url" | "video_url") => {
                            let (mime, bytes) = data(item)?;
                            parts.push(json!({"inlineData":{"mimeType":mime,"data":bytes}}));
                        }
                        _ => return Err(Error::Invalid("Unsupported Gemini input")),
                    }
                }
            }
            let mut calls = m["tool_calls"].as_array().into_iter().flatten();
            let mut call = |v: &Value, local: bool| -> Result<Value> {
                let id = v["id"]
                    .as_str()
                    .ok_or(Error::Invalid("Missing local tool ID"))?;
                let name = v["function"]["name"]
                    .as_str()
                    .ok_or(Error::Invalid("Missing tool name"))?;
                let mut body = json!({"name":name,"args":arguments(v)?});
                if !local {
                    body["id"] = json!(id)
                }
                pending.insert(id.to_owned(), (name.to_owned(), local));
                Ok(body)
            };
            if let Some(private) = m["_private"].as_array() {
                for part in private {
                    if part["_call"] == true {
                        let Some(v) = calls.next() else {
                            return Err(Error::Invalid("Missing signed function call"));
                        };
                        let mut out = json!({"functionCall":call(v,part["_local"]==true)?});
                        if let Some(sig) = part.get("thoughtSignature") {
                            out["thoughtSignature"] = sig.clone()
                        }
                        parts.push(out);
                    } else {
                        parts.push(part.clone());
                    }
                }
                if calls.next().is_some() {
                    return Err(Error::Invalid("Incomplete Gemini continuation"));
                }
            } else {
                if !text.trim().is_empty() {
                    parts.push(json!({"text":text}))
                }
                for v in calls {
                    parts.push(json!({"functionCall":call(v,false)?}))
                }
            }
            // H uses this neutral adapter-only line for a welcome message
            // before the first user. It must never become a branch node.
            if model && contents.is_empty() && !parts.is_empty() {
                contents.push(json!({"role":"user","parts":[{"text":"(start)"}]}))
            }
            merge(
                &mut contents,
                "parts",
                if model { "model" } else { "user" },
                parts,
            );
        }
        if !pending.is_empty() {
            return Err(Error::Invalid("Missing Gemini result"));
        }
        if contents.is_empty() {
            return Err(Error::Invalid("GenerateContent needs at least one message"));
        }
        let mut body = json!({"contents":contents});
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts":system})
        }
        Ok(body)
    }
}

#[cfg(test)]
#[test]
fn ephemeral_cache_marks_follow_the_two_latest_user_and_tool_boundaries() {
    let mut rows = vec![json!({"role":"system","content":"😀".repeat(3999)})];
    let user = json!({"role":"user","content":"a"});
    let call = json!({"role":"assistant","content":"x"});
    let result = json!({"role":"tool","content":"x"});
    rows.push(user.clone());
    assert!(cache_marks(&rows).is_empty());
    // Assistant or dynamic post-history context after an anchor does not count.
    rows.push(json!({"role":"system","content":"long message"}));
    assert!(cache_marks(&rows).is_empty());
    rows.push(user.clone());
    assert_eq!(cache_marks(&rows), vec![3, 1]);
    rows.extend([
        call.clone(),
        result.clone(),
        result.clone(),
        user,
        call.clone(),
        result.clone(),
    ]);
    assert_eq!(cache_marks(&rows), vec![9, 7, 6, 3]);
    rows.extend([call, result.clone(), result]);
    assert_eq!(cache_marks(&rows), vec![12, 9, 7, 3]);
    rows[0]["content"] = json!("");
    assert!(cache_marks(&rows).is_empty());
    assert!(cache_marks(&[json!({"role":"user","content":[{"type":"image_url","image_url":{"url":"A".repeat(10000)}}]})]).is_empty());
}
