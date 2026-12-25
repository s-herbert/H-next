use super::*;
use serde::Deserialize;

/// Epoch milliseconds for inspection. Predictions only cover voice frames
/// submitted through the unmuted mix. They never authorize an action.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpeechCut {
    pub requested_ms: i64,
    pub estimated_output_end_ms: Option<i64>,
}
/// Public captions and estimated voice delivery are deliberately independent.
/// Ranges refer to UTF-8 offsets in displayed, excluding any Stop flush.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Progress {
    pub displayed: String,
    pub voiced: Vec<std::ops::Range<usize>>,
    pub partial_word: Option<String>,
    pub interrupted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_cut: Option<SpeechCut>,
    pub flushed_from: Option<usize>,
}

impl From<&str> for Progress {
    fn from(displayed: &str) -> Self {
        Self {
            displayed: displayed.into(),
            ..Self::default()
        }
    }
}

impl Progress {
    /// Normal captions may omit formatting and fenced snippets. A Stop
    /// reveals the original text, so translate audible ranges before
    /// replacing the display string. Never index raw UTF-8 by spoken bytes.
    pub(super) fn flush(&mut self, line: String) {
        let mut from = self.displayed.len();
        if !line.starts_with(&self.displayed) {
            let mut source = crate::speech::visible_source(&line);
            let mut mapping = Vec::new();
            let mut matched = true;
            for (pos, c) in self
                .displayed
                .char_indices()
                .filter(|(_, c)| !c.is_whitespace())
            {
                let Some((raw, glyph)) = source.next() else {
                    matched = false;
                    break;
                };
                if c != glyph {
                    matched = false;
                    break;
                }
                mapping.push((pos, raw, c.len_utf8()));
            }
            if matched {
                from = mapping.last().map_or(0, |(_, raw, width)| raw + width);
                self.voiced.retain_mut(|range| {
                    let first = mapping.partition_point(|(pos, _, _)| *pos < range.start);
                    let end = mapping.partition_point(|(pos, _, _)| *pos < range.end);
                    if first >= end {
                        return false;
                    }
                    let (_, last, width) = mapping[end - 1];
                    *range = mapping[first].1..last + width;
                    true
                });
            } else {
                from = 0;
                self.voiced.clear();
                self.partial_word = None;
            }
        }
        self.flushed_from = Some(from);
        self.displayed = line;
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct DraftInput {
    pub text: String,
    pub files: Vec<(String, Vec<u8>)>,
}
impl DraftInput {
    pub fn empty(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty()
    }
}

#[derive(Debug)]
pub struct Queued {
    pub turn: Id,
    pub token: u64,
    pub input: DraftInput,
}

/// Both automatic send and promotion consume the same ticket. A late Enter
/// from an old view cannot consume new input, even on the same turn.
#[derive(Default)]
pub struct InputQueue {
    sequence: u64,
    slot: Option<Queued>,
}
impl InputQueue {
    pub fn pending(&self) -> Option<&Queued> {
        self.slot.as_ref()
    }
    pub fn queue(&mut self, turn: Id, input: DraftInput) -> Result<u64> {
        if self.slot.is_some() || input.empty() {
            return Err(Error::Invalid("queue occupied or input empty"));
        }
        self.sequence += 1;
        self.slot = Some(Queued {
            turn,
            token: self.sequence,
            input,
        });
        Ok(self.sequence)
    }
    pub fn take(&mut self, turn: Id, token: u64) -> Option<DraftInput> {
        self.slot
            .take_if(|q| q.turn == turn && q.token == token)
            .map(|q| q.input)
    }
}

impl Store {
    pub fn append_input(&mut self, call: Id, input: &DraftInput, stamp: i64) -> Result<Id> {
        if input.empty() {
            return Err(Error::Invalid("empty message"));
        }
        let tx = self.0.unchecked_transaction()?;
        let id = self.add_input(call, &input.text, &input.files, stamp)?;
        tx.commit()?;
        Ok(id)
    }
    pub(super) fn add_input(
        &self,
        call: Id,
        text: &str,
        files: &[(String, Vec<u8>)],
        stamp: i64,
    ) -> Result<Id> {
        if text.trim().is_empty() && files.is_empty() {
            return Err(Error::Invalid("empty message"));
        }
        let parent = self.selected(call)?;
        let vars = self.call_state(call)?.variables;
        let tx = &self.0;
        let id = insert(
            tx,
            call,
            parent,
            &Line {
                role: Role::User,
                speaker: Some("user"),
                name: vars
                    .get("user")
                    .map(String::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("You"),
                text,
                stamp,
            },
        )?;
        for (mime, bytes) in files {
            tx.execute(
                "INSERT INTO attachment(mime,bytes) VALUES(?,?)",
                params![mime, bytes],
            )?;
            tx.execute(
                "INSERT INTO attached VALUES(?,?)",
                [id, tx.last_insert_rowid()],
            )?;
        }
        select(tx, call, Some(id))?;

        Ok(id)
    }

    /// Terminal task reports are passive. Never wake a model, change the
    /// selected branch or authorize a dispatch on receipt.
    pub fn report(&mut self, request: Id, task: &str, outcome: &str) -> Result<bool> {
        if task.trim().is_empty() {
            return Err(Error::Invalid("empty task identity"));
        }
        Ok(self.0.execute(
            "INSERT INTO task_report VALUES(?,?,?) ON CONFLICT(request,task) DO NOTHING",
            params![request, task, outcome],
        )? == 1)
    }
    pub fn reports(&self, call: Id, tip: Id) -> Result<Vec<(Id, String, String)>> {
        if !self
            .0
            .prepare_cached("SELECT 1 FROM message WHERE conversation=? AND id=?")?
            .exists([call, tip])?
        {
            return Err(Error::Invalid("foreign branch"));
        }
        // The report inbox needs only identity and visibility. Avoid
        // loading entire message bodies into memory for a long call.
        let mut stmt=self.0.prepare_cached(
            "WITH RECURSIVE path(id,parent,hidden) AS (
                SELECT id,parent,hidden FROM message WHERE conversation=?1 AND id=?2
                UNION SELECT m.id,m.parent,m.hidden FROM path p JOIN message m ON m.id=p.parent WHERE m.conversation=?1
             )
             SELECT r.request,r.task,r.outcome FROM path p
             JOIN turn t ON t.reply=p.id JOIN request q ON q.turn=t.id
             JOIN task_report r ON r.request=q.id WHERE NOT p.hidden ORDER BY r.rowid")?;
        Ok(stmt
            .query_map([call, tip], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn late_usage(&mut self, turn: Id, request: Id, usage: &Value) -> Result<bool> {
        if !usage.is_object() {
            return Err(Error::Invalid("expected usage object"));
        }
        let tx = self.0.transaction()?;
        let Some((route, settings)) = tx
            .query_row(
                "SELECT t.route,t.generation FROM turn t JOIN request q ON t.id=q.turn
             WHERE q.id=? AND q.turn=? AND q.state<>'running' AND q.usage IS NULL",
                params![request, turn],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
        else {
            return Ok(false);
        };
        let route: Route = decode(&route)?;
        let settings: crate::generation::Settings = settings
            .as_deref()
            .map(decode)
            .transpose()?
            .unwrap_or_default();
        let charge = settings.charge(&route.protocol, usage);
        changed(tx.execute("UPDATE request SET usage=?, charge=? WHERE id=? AND turn=? AND state<>'running' AND usage IS NULL",
            params![encode(usage)?,charge.as_ref().map(encode).transpose()?,request,turn])?)?;
        tx.commit()?;
        Ok(true)
    }
    /// Only call this when the local execution gate atomically rejected
    /// a pending command. A timeout or a missing receipt is not evidence.
    pub fn withdraw_dispatch(&mut self, action: Action) -> Result<bool> {
        Ok(self.0.execute(
            "UPDATE effect SET state='cancelled',result='Cancelled before output'
             WHERE id=? AND dispatch_key=? AND state IN ('dispatched','unknown')",
            params![sql_id(action.id)?, encode(&action)?],
        )? == 1)
    }
    /// The original dispatch token is required even after restart. A late
    /// observation corrects history but never releases a dependent step.
    pub fn confirm_late(&mut self, action: Action, success: bool, result: &str) -> Result<bool> {
        Ok(self.0.execute(
            "UPDATE effect SET state=?,result=? WHERE id=? AND dispatch_key=? AND state='unknown'",
            params![
                if success { "confirmed" } else { "failed" },
                result,
                sql_id(action.id)?,
                encode(&action)?
            ],
        )? == 1)
    }

    pub(super) fn cut(
        &mut self,
        a: &Attempt,
        stream: &Stream,
        current: Option<Option<Id>>,
        mut p: Progress,
        steer: Option<&DraftInput>,
    ) -> Result<Option<Attempt>> {
        if let Some(input) = steer {
            if input.empty() {
                return Err(Error::Invalid("empty steer"));
            }
            a.check_steer(input, true)?;
        }
        // Build the follow-up with the same connection before commit. A
        // failed read must not consume the queue or orphan a running request.
        let tx = self.0.unchecked_transaction()?;
        let (running,body):(bool,String)=tx.query_row("SELECT q.state='running',q.body FROM request q JOIN turn t ON t.id=q.turn
            WHERE q.id=? AND t.id=? AND t.reply=? AND NOT t.stopped AND q.id=(SELECT max(id) FROM request WHERE turn=t.id)",
            params![a.request,a.turn,a.reply], |r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Error::Invalid("stale interruption"))?;
        if running {
            Received::from_stream(stream).record(&tx, a, "interrupted", None, None)?;
        }
        p.interrupted = true;
        let stop = steer.is_none();
        if running || current.is_some() {
            let effect = current.flatten();
            let (prior, line) = if let Some(id) = effect {
                let line:String=tx.query_row("SELECT json_extract(arguments,'$.text') FROM effect WHERE request=? AND id=? AND owner IS NULL AND state='proposed'",[a.request,id],|r|r.get(0))?;
                (get(&tx, a.reply)?.text, line)
            } else {
                (
                    a.prior.clone(),
                    if running { stream.dialogue() } else { body },
                )
            };
            if stop
                && (!running || a.generation.opening(&line) == crate::generation::Opening::Clear)
            {
                p.flush(line);
            }
            if let Some(id) = effect {
                changed(tx.execute(
                    "UPDATE effect SET delivery=? WHERE id=?",
                    params![encode(&p)?, id],
                )?)?;
            } else {
                changed(tx.execute(
                    "UPDATE request SET shown=?,delivery=? WHERE id=?",
                    params![p.displayed, encode(&p)?, a.request],
                )?)?;
            }
            changed(tx.execute(
                "UPDATE message SET body=? WHERE id=?",
                params![append(&prior, &p.displayed), a.reply],
            )?)?;
        }
        let reason = if stop { "Stop" } else { "Steer" };
        tx.execute("UPDATE effect SET state=CASE state WHEN 'proposed' THEN 'cancelled' ELSE 'unknown' END,result=?
            WHERE request=? AND state IN ('proposed','dispatched')",params![reason,a.request])?;
        let next = if let Some(input) = steer {
            if let Some(call) = tx
                .query_row(
                    "SELECT conversation FROM pending_input WHERE turn=?",
                    [a.turn],
                    |r| r.get(0),
                )
                .optional()?
            {
                composer::consume(&tx, call, Some(a.turn))?;
            }
            tx.execute(
                "INSERT INTO request(turn,steer) VALUES(?,?)",
                params![a.turn, input.text],
            )?;
            let next = tx.last_insert_rowid();
            for (mime, bytes) in &input.files {
                tx.execute(
                    "INSERT INTO attachment(mime,bytes) VALUES(?,?)",
                    params![mime, bytes],
                )?;
                tx.execute(
                    "INSERT INTO steer_file VALUES(?,?)",
                    [next, tx.last_insert_rowid()],
                )?;
            }
            Some(self.continued(a, next)?)
        } else {
            composer::recover(&tx, Some(a.turn))?;
            changed(tx.execute("UPDATE turn SET stopped=1 WHERE id=?", [a.turn])?)?;
            None
        };
        tx.commit()?;
        Ok(next)
    }
    fn continued(&self, a: &Attempt, request: Id) -> Result<Attempt> {
        let prior = self.message(a.reply)?.text;
        let rounds = self.exchanges(a.reply, &prior)?;
        if rounds.last().is_none_or(|r| r.steer.is_none()) {
            return Err(Error::Invalid("missing steer context"));
        }
        let mut parts = a.parts.clone();
        parts.retain(|p| p.original != Some(a.reply));
        let part = Part {
            original: Some(a.reply),
            role: Role::Assistant,
            name: Some(a.plan.display.clone()),
            speaker: Some(a.plan.speaker.clone()),
            attachments: vec![],
            text: prior.clone(),
            rounds,
        };
        let mut media = a.media.clone();
        if part
            .rounds
            .last()
            .is_some_and(|r| !r.attachments.is_empty())
        {
            self.add_media(
                std::sync::Arc::make_mut(&mut media),
                std::slice::from_ref(&part),
            )?;
        }
        parts.push(part);
        Ok(Attempt {
            observation: None,
            private: a.private.clone(),
            generation: a.generation.clone(),
            turn: a.turn,
            request,
            reply: a.reply,
            plan: a.plan.clone(),
            local_only: a.local_only,
            parts,
            prompts: a.prompts.clone(),
            prior,
            media,
            owners: a.owners.clone(),
        })
    }
}

#[test]
fn flush_maps_voice_to_the_real_unicode_word_after_format_and_code() {
    let mut p = Progress {
        displayed: "All\n🌿 fine".into(),
        voiced: vec![0..3, 4..8, 9..13],
        ..Default::default()
    };
    let raw = "**All**\n```\n🌿 fine\n```\n🌿   _fine_ next";
    p.flush(raw.into());
    assert_eq!(
        p.voiced
            .iter()
            .map(|r| &p.displayed[r.clone()])
            .collect::<Vec<_>>(),
        ["All", "🌿", "fine"]
    );
    assert_eq!(p.voiced[1].start, raw.rfind('🌿').unwrap());
    assert_eq!(&p.displayed[p.flushed_from.unwrap()..], "_ next");
}
