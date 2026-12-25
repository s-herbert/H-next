mod native;
use super::*;
use crate::prompt::Exchange;

impl Store {
    pub(super) fn exchanges(&self, reply: Id, visible: &str) -> Result<Vec<Exchange>> {
        let mut anchor = Part::plain(Role::Assistant, visible.to_owned());
        anchor.original = Some(reply);
        self.expand_history(std::slice::from_mut(&mut anchor))?;
        Ok(anchor.rounds)
    }

    /// Two reads for a branch of any depth. Match by durable ID, never by
    /// name, text or position in the current preset. Triggers use Part.text.
    pub(super) fn expand_history(&self, history: &mut [Part]) -> Result<()> {
        let replies = history
            .iter()
            .filter(|p| p.role == Role::Assistant)
            .filter_map(|p| p.original)
            .collect::<Vec<_>>();
        if replies.is_empty() {
            return Ok(());
        }
        let effects = self.effects_for(&replies)?;
        let mut by_request = std::collections::HashMap::<Id, Vec<RecordedEffect>>::new();
        let mut pending = std::collections::HashSet::new();
        for (reply, calls) in effects {
            for call in calls {
                if matches!(call.state.as_str(), "proposed" | "dispatched") {
                    pending.insert(reply);
                }
                by_request.entry(call.request).or_default().push(call);
            }
        }
        let mut stmt=self.0.prepare_cached(
            "SELECT q.id,coalesce(q.shown,q.body),q.steer,q.delivery,
            (SELECT json_group_array(attachment) FROM steer_file WHERE request=q.id), t.reply
            FROM json_each(?) j JOIN turn t ON t.reply=j.value JOIN request q ON q.turn=t.id ORDER BY q.id")?;
        let mut rows = stmt.query([encode(&replies)?])?;
        let mut rounds = std::collections::HashMap::<Id, Vec<Exchange>>::new();
        while let Some(row) = rows.next()? {
            let id = row.get::<_, Id>(0)?;
            let reply = row.get::<_, Id>(5)?;
            if pending.contains(&reply) {
                continue;
            }
            let round = Exchange {
                text: row.get(1)?,
                steer: row.get(2)?,
                delivery: row
                    .get::<_, Option<String>>(3)?
                    .as_deref()
                    .map(decode)
                    .transpose()?,
                attachments: decode(&row.get::<_, String>(4)?)?,
                calls: by_request.remove(&id).unwrap_or_default(),
            };
            if round.steer.is_some()
                || round.delivery.is_some()
                || !round.text.is_empty()
                || !round.calls.is_empty()
            {
                rounds.entry(reply).or_default().push(round);
            }
        }
        for p in history {
            let Some(history) = p.original.and_then(|id| rounds.remove(&id)) else {
                continue;
            };
            if !history
                .iter()
                .any(|r| r.steer.is_some() || r.delivery.is_some() || !r.calls.is_empty())
            {
                continue;
            }
            let mut composed = String::new();
            for r in &history {
                composed = append(&composed, &r.text);
                for c in &r.calls {
                    if c.state == "presented" {
                        composed = append(
                            &composed,
                            c.arguments["text"]
                                .as_str()
                                .ok_or(Error::Invalid("invalid speech record"))?,
                        );
                    } else if let Some(progress) = &c.delivery {
                        composed = append(&composed, &progress.displayed);
                    }
                }
            }
            // Do not resurrect prior dialogue after an in-place edit.
            if composed == p.text {
                p.rounds = history;
            }
        }
        Ok(())
    }

    /// Automatic user prompts need a completed delivery on the latest
    /// request. A refused, action-only or partially delivered response is
    /// never permission for another user turn.
    pub fn delivered_reply(&self, a: &Attempt) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM request q JOIN turn t ON q.turn=t.id JOIN message m ON m.id=t.reply
             WHERE q.id=? AND q.turn=? AND t.reply=? AND NOT m.hidden AND NOT t.stopped AND q.state IN ('complete','calls')
               AND ((trim(q.body)<>'' AND q.shown=q.body) OR EXISTS(SELECT 1 FROM effect WHERE request=q.id AND state='presented'))
               AND NOT EXISTS(SELECT 1 FROM effect WHERE request=q.id AND state NOT IN ('presented','confirmed'))
               AND NOT EXISTS(SELECT 1 FROM request n WHERE n.turn=t.id AND n.id>q.id))",
             params![a.request,a.turn,a.reply],|r|r.get(0))?)
    }

    /// A reply has one stable anchor across up to three follow-ups. Preserve
    /// the accepted route and input even when another call is now selected.
    pub fn follow_up(&mut self, previous: &Attempt) -> Result<Option<Attempt>> {
        self.continue_with(previous, None)
    }
    pub fn continue_with(
        &mut self,
        previous: &Attempt,
        png: Option<&mut Vec<u8>>,
    ) -> Result<Option<Attempt>> {
        if png
            .as_ref()
            .is_some_and(|b| b.len() > 4 * 1024 * 1024 || !b.starts_with(b"\x89PNG\r\n\x1a\n"))
        {
            return Err(Error::Invalid("Invalid video observation"));
        }
        let Some((state, count)) = self
            .0
            .query_row(
                "SELECT state,(SELECT count(*) FROM request WHERE turn=q.turn AND id>=coalesce((SELECT max(id) FROM request WHERE turn=q.turn AND steer IS NOT NULL),0))
            FROM request q JOIN turn t ON t.id=q.turn JOIN message m ON m.id=t.reply
            WHERE q.id=? AND q.turn=? AND t.reply=? AND NOT m.hidden AND NOT t.stopped AND
            NOT EXISTS(SELECT 1 FROM request later WHERE later.turn=q.turn AND later.id>q.id)",
                params![previous.request, previous.turn, previous.reply],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        if state != "calls" || count >= 4 {
            return Ok(None);
        }
        let prior = self.message(previous.reply)?.text;
        let rounds = self.exchanges(previous.reply, &prior)?;
        let Some(last) = rounds.last() else {
            return Ok(None);
        };
        if last.calls.is_empty()
            || last.calls.iter().any(|e| {
                e.request != previous.request
                    || matches!(e.state.as_str(), "unknown" | "cancelled")
                    || (e.state == "skipped" && e.result.as_deref() != Some("Dependency"))
            })
        {
            return Ok(None);
        }
        let failed = last.calls.iter().any(|e| e.state == "failed");
        let spoken =
            !last.text.trim().is_empty() || last.calls.iter().any(|e| e.state == "presented");
        if !failed && spoken && png.is_none() {
            return Ok(None);
        }
        let mut parts = previous.parts.clone();
        parts.retain(|p| p.original != Some(previous.reply));
        parts.push(Part {
            role: Role::Assistant,
            attachments: vec![],
            original: Some(previous.reply),
            speaker: Some(previous.plan.speaker.clone()),
            name: Some(previous.plan.display.clone()),
            text: prior.clone(),
            rounds,
        });
        self.0
            .execute("INSERT INTO request(turn) VALUES(?)", [previous.turn])?;
        Ok(Some(Attempt {
            observation: png.map(|bytes| attachments::Observation(std::mem::take(bytes))),
            private: previous.private.clone(),
            generation: previous.generation.clone(),
            turn: previous.turn,
            request: self.0.last_insert_rowid(),
            reply: previous.reply,
            plan: previous.plan.clone(),
            local_only: previous.local_only,
            parts,
            prompts: previous.prompts.clone(),
            prior,
            media: previous.media.clone(),
            owners: previous.owners.clone(),
        }))
    }
}

// Apply only at the provider boundary. The original stack order, history
// marker and tool pairs remain available when returning to another model.
fn combine_system(messages: &mut Vec<Value>) -> Result<()> {
    let mut instructions = String::new();
    let mut count = 0;
    for m in messages.iter().filter(|m| m["role"] == "system") {
        let text = m["content"]
            .as_str()
            .ok_or(Error::Invalid("Cannot combine non-text system messages"))?;
        if count > 0 {
            instructions.push_str("\n\n");
        }
        instructions.push_str(text);
        count += 1;
    }
    if count == 0 || count == 1 && messages[0]["role"] == "system" {
        return Ok(());
    }
    messages.retain(|m| m["role"] != "system");
    messages.insert(
        0,
        serde_json::json!({"role":"system","content":instructions}),
    );
    Ok(())
}

impl Attempt {
    pub fn route(&self) -> &Route {
        &self.plan.route
    }
    pub fn chat_messages(&self, actual: &Route) -> Result<Vec<Value>> {
        if !matches!(actual.protocol.as_str(), "chat" | "openrouter") {
            return Err(Error::Invalid("expected Chat Completions"));
        }
        let mut messages = self.messages(actual, true)?;
        if self.generation().single_system {
            combine_system(&mut messages)?;
        }
        Ok(messages)
    }
    fn messages(&self, actual: &Route, names: bool) -> Result<Vec<Value>> {
        use serde_json::json;
        let mut messages = vec![];
        let mut used = std::collections::HashSet::<String>::new();
        for p in self.outbound(actual)? {
            let named = |mut v: Value| {
                if names
                    && let Some(name) = &p.name
                    && (1..=64).contains(&name.len())
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                {
                    v["name"] = json!(name);
                }
                v
            };
            if !p.attachments.is_empty() {
                if p.role != Role::User || !p.rounds.is_empty() {
                    return Err(Error::Invalid("unsupported attachment role"));
                }
                messages.push(named(
                    json!({"role":p.role,"content":self.media.chat_content(p)?}),
                ));
                continue;
            }
            if p.rounds.is_empty() {
                messages.push(named(json!({"role":p.role,"content":p.text})));
                continue;
            }
            for round in &p.rounds {
                if let Some(input) = &round.steer {
                    let mut turn = Part::plain(Role::User, input.clone());
                    turn.attachments.clone_from(&round.attachments);
                    let content = if turn.attachments.is_empty() {
                        json!(input)
                    } else {
                        self.media.chat_content(&turn)?
                    };
                    messages.push(json!({"role":"user","content":content}));
                }
                if let Some(progress) = &round.delivery
                    && progress.interrupted
                {
                    messages.push(json!({"role":"system","content":"Previous delivery interrupted. Only displayed text is included. Do not assume it was heard."}));
                }
                if round.text.is_empty() && round.calls.is_empty() {
                    continue;
                }
                let mut assistant = json!({"role":"assistant","content":round.text});
                // Providers may reuse call IDs across requests. Remap collisions
                // only on the wire, keeping each result joined to its own call.
                let ids = round
                    .calls
                    .iter()
                    .enumerate()
                    .map(|(slot, e)| {
                        // On positional hosts each assistant block starts
                        // a fresh list. Relabel only the final wire pairs.
                        if actual.protocol == "chat"
                            && self.generation().chat
                                == crate::generation::ChatProfile::KimiPositional
                        {
                            return format!("{}:{slot}", e.name);
                        }
                        let mut id = e.external_id.clone();
                        let mut n = 0;
                        while !used.insert(id.clone()) {
                            id = format!("call_{}_{}", e.id, n);
                            n += 1;
                        }
                        id
                    })
                    .collect::<Vec<_>>();
                if !round.calls.is_empty() {
                    assistant["tool_calls"]=Value::Array(round.calls.iter().zip(&ids).map(|(e,id)|
                        json!({"type":"function","id":id,"function":{"name":e.name,"arguments":e.arguments.to_string()}})
                    ).collect());
                }
                if p.original == Some(self.reply)
                    && let Some(first) = round.calls.first()
                    && let Some(private) = self.private.get(&first.request)
                {
                    match actual.protocol.as_str() {
                        "chat" if !private.reasoning_content.is_empty() => {
                            assistant["reasoning_content"] = json!(private.reasoning_content);
                        }
                        "openrouter" if !private.router.is_empty() => {
                            assistant["reasoning_details"] = Value::Array(private.router.clone());
                        }
                        "responses" if !private.reasoning.is_empty() => {
                            assistant["_private"] = json!(private.reasoning);
                        }
                        "anthropic" | "gemini" if !private.blocks.is_empty() => {
                            let mut blocks = private.blocks.clone();
                            if round.delivery.as_ref().is_some_and(|p| p.interrupted) {
                                native::limit_dialogue(&mut blocks, &round.text);
                            }
                            assistant["_private"] = Value::Array(blocks);
                        }
                        _ => {}
                    }
                }
                messages.push(named(assistant));
                for (e, id) in round.calls.iter().zip(ids) {
                    let mut outcome = json!({"status":e.state,"result":e.result});
                    if let Some(delivery) = &e.delivery
                        && delivery.interrupted
                    {
                        outcome["delivery"] = json!(delivery);
                    }
                    messages.push(
                        json!({"role":"tool","tool_call_id":id,"content":outcome.to_string()}),
                    );
                }
            }
        }
        if let Some(rule) = self.generation().prose()? {
            rule.messages(&mut messages, &actual.protocol)?;
        }
        if let Some(image) = &self.observation {
            if self.generation().text_only {
                return Err(Error::Invalid("This connection cannot receive a frame"));
            }
            messages.push(image.message());
        }
        Ok(messages)
    }
}

impl Attempt {
    /// Full eligible history on every request. No opaque state crosses a
    /// route, prompt or branch switch.
    pub fn responses_input(&self, actual: &Route) -> Result<Vec<Value>> {
        use serde_json::json;
        if actual.protocol != "responses" {
            return Err(Error::Invalid("expected Responses"));
        }
        let mut input = vec![];
        for message in self.messages(actual, false)? {
            if message["role"] == "tool" {
                input.push(json!({"type":"function_call_output","call_id":message["tool_call_id"],"output":message["content"]}));
                continue;
            }
            let content = &message["content"];
            if let Some(parts) = content.as_array() {
                let mut media = Vec::new();
                for part in parts {
                    media.push(match part["type"].as_str(){
                        Some("image_url")=>json!({"type":"input_image","image_url":part["image_url"]["url"]}),
                        Some("text")=>json!({"type":"input_text","text":part["text"]}),
                        _=>return Err(Error::Invalid("Responses cannot send this attachment. Choose a compatible endpoint or remove the file.")),
                    })
                }
                input.push(json!({"role":message["role"],"content":media}));
            } else if content.as_str().is_some_and(|t| !t.is_empty()) {
                input.push(json!({"role":message["role"],"content":content}));
            }
            if let Some(calls) = message["tool_calls"].as_array() {
                let mut private = message["_private"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .peekable();
                for i in 0..=calls.len() {
                    while private
                        .peek()
                        .is_some_and(|r| r[0].as_u64() == Some(i as u64))
                    {
                        input.push(private.next().unwrap()[1].clone())
                    }
                    if let Some(c) = calls.get(i) {
                        input.push(json!({"type":"function_call","call_id":c["id"],"name":c["function"]["name"],"arguments":c["function"]["arguments"]}));
                    }
                }
                if private.next().is_some() {
                    return Err(Error::Invalid("Incompatible private continuation"));
                }
            }
        }
        Ok(input)
    }
}
