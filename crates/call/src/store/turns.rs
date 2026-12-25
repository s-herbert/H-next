use super::*;
use crate::{
    chat::{Response, Stream},
    lane::{Action, Failure, Intent, Outcome},
    prompt::{Assembly, LivePrompts, Observations, Part, Preset, Route, portable},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub(super) fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Error::Invalid("cannot serialize record"))
}
pub(super) fn decode<T: DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|_| Error::Invalid("invalid stored record"))
}

/// A snapshot of explicit settings. No automatic matching of ambiguous presets.
#[derive(Clone, Debug)]
pub struct Plan {
    pub revision: Id,
    pub route: Route,
    pub speaker: String,
    pub display: String,
}
#[derive(Clone, Copy, Debug)]
pub enum Source {
    Selected,
    Retry(Id),
}

pub enum AcceptedInput<'a> {
    New(&'a DraftInput),
    Composer(&'a DraftInput),
    Queued(Id, &'a DraftInput),
    Edit(Id, &'a str),
    EditTextOnly(Id, &'a str),
    Existing(Source),
}
#[derive(Default)]
pub struct Offered {
    pub generation: crate::generation::Settings,
    pub owners: std::collections::BTreeMap<String, u64>,
    pub definitions: Option<Value>,
}

#[derive(Debug)]
pub struct Attempt {
    observation: Option<attachments::Observation>,
    generation: crate::generation::Settings,
    // Only descendants of the same accepted turn inherit these items.
    private: std::collections::BTreeMap<Id, std::sync::Arc<crate::chat::Private>>,
    pub turn: Id,
    pub request: Id,
    pub reply: Id,
    plan: Plan,
    local_only: bool,
    parts: Vec<Part>,
    prompts: std::sync::Arc<LivePrompts>,
    prior: String,
    media: std::sync::Arc<attachments::Media>,
    owners: std::collections::BTreeMap<String, u64>,
}
impl Attempt {
    pub fn prior_dialogue(&self) -> &str {
        &self.prior
    }
    pub fn generation(&self) -> &crate::generation::Settings {
        &self.generation
    }
    /// Refresh only the sampled slots owned when this turn began. No
    /// history, setup or trigger selection is re-read from the current UI.
    pub fn refresh_live(&mut self, live: &Observations) -> Result<()> {
        self.prompts.update(&mut self.parts, live)
    }
    /// A steer goes to the active request's destination. Never expand
    /// it from the new preset that may be waiting for the next send.
    pub fn resolve_steer(&self, template: &str, live: &Observations) -> Result<String> {
        crate::prompt::interpolate(template, &self.prompts.values(live))
    }
    pub fn remember(&mut self, r: &mut Response) {
        if r.terminal == crate::chat::Terminal::Calls {
            self.private.insert(
                self.request,
                std::sync::Arc::new(std::mem::take(&mut r.private)),
            );
        }
    }
    pub fn outbound(&self, actual: &Route) -> Result<&[Part]> {
        if actual != &self.plan.route {
            return Err(Error::Invalid("destination changed"));
        }
        actual.check(self.local_only)?;
        Ok(&self.parts)
    }
}
#[derive(Debug)]
pub struct Provenance {
    pub generation: Option<crate::generation::Settings>,
    pub provider: Option<String>,
    pub charge: Option<crate::generation::Charge>,
    pub plan: Plan,
    pub state: String,
    pub model: Option<String>,
    pub usage: Option<Value>,
    pub request: Id,
    pub generated: String,
    /// Terminal task reports stay on the request that initiated them.
    /// Inspecting one never creates a new turn or resubmits an effect.
    pub tasks: Vec<(String, String)>,
    pub fragments: std::collections::BTreeMap<u64, crate::chat::Fragment>,
    pub steer: Option<String>,
    pub delivery: Option<Progress>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedEffect {
    pub request: Id,
    pub id: Id,
    pub external_id: String,
    pub name: String,
    pub arguments: Value,
    pub state: String,
    pub result: Option<String>,
    pub delivery: Option<Progress>,
}
/// The original identity behind a wire name. This is evidence, never
/// permission to run anything in the currently active package.
#[derive(Debug)]
pub struct ReplayCandidate {
    pub reply: Id,
    pub id: Id,
    pub package: String,
    pub tool: String,
    pub arguments: Value,
}
pub struct Attribution {
    pub provider: String,
    pub model: String,
    pub revision: Id,
    pub state: String,
}
impl Store {
    pub fn new_preset(&mut self, name: &str) -> Result<Id> {
        Ok(self.0.query_row(
            "INSERT INTO preset(name) VALUES(?) RETURNING id",
            [name],
            |r| r.get(0),
        )?)
    }
    pub fn revise(&mut self, preset: Id, doc: &Preset) -> Result<Id> {
        doc.check_history()?;
        doc.validate()?;
        self.check_pins(doc)?;
        Ok(self.0.query_row(
            "INSERT INTO revision(preset,document)
            SELECT id,? FROM preset WHERE id=? AND NOT removed RETURNING id",
            params![encode(doc)?, preset],
            |r| r.get(0),
        )?)
    }
    pub fn inspect(&self, revision: Id) -> Result<Preset> {
        Rows(&self.0).inspect(revision)
    }
    pub fn retire(&mut self, preset: Id) -> Result<()> {
        changed(
            self.0
                .execute("UPDATE preset SET removed=1 WHERE id=?", [preset])?,
        )
    }
    pub fn bind(&mut self, call: Id, plan: &Plan) -> Result<()> {
        let preset = self.inspect(plan.revision)?;
        preset.for_route(&plan.route)?;
        if plan.speaker.trim().is_empty() {
            return Err(Error::Invalid("missing speaker"));
        }
        changed(self.0.execute("INSERT INTO binding(conversation,revision,route,speaker,display)
          SELECT ?,r.id,?,?,? FROM revision r JOIN preset p ON p.id=r.preset WHERE r.id=? AND NOT p.removed
          ON CONFLICT(conversation) DO UPDATE SET revision=excluded.revision,route=excluded.route,
          speaker=excluded.speaker,display=excluded.display",
          params![call,encode(&plan.route)?,plan.speaker,plan.display,plan.revision])?)
    }
    fn resolve(
        &self,
        call: Id,
        source: Source,
        live: &Observations,
    ) -> Result<(Plan, Option<Id>, bool, Assembly)> {
        let parent = match source {
            Source::Selected => self.selected(call)?,
            Source::Retry(id) => {
                let m = self.message(id)?;
                if m.conversation != call || m.role != Role::Assistant {
                    return Err(Error::Invalid("not a reply in this call"));
                }
                m.parent
            }
        };
        let (revision,route,speaker,display):(Id,String,String,String)=self.0.query_row(
            "SELECT b.revision,b.route,b.speaker,b.display FROM binding b JOIN revision r ON b.revision=r.id
             JOIN preset p ON p.id=r.preset WHERE b.conversation=? AND NOT p.removed",[call],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?.ok_or(Error::Invalid("choose a valid preset and route"))?;
        let plan = Plan {
            revision,
            route: decode(&route)?,
            speaker,
            display,
        };
        let saved = self.inspect(revision)?;
        let (preset, _) = saved.for_route(&plan.route)?;
        let mut parts = self.assemble_branch(call, parent, &preset, live, None)?;
        // Selection has already passed tags, groups, trigger matching
        // and the empty-text filter. Only the immutable source carries
        // the variant identities that were resolved before assembly.
        let mut blocks = saved.blocks.iter();
        for entry in &mut parts.selection {
            let source = blocks
                .find(|b| b.id == entry.block)
                .ok_or(Error::Invalid("Unknown applied prompt"))?;
            entry.variant = source.options.variant_for(&plan.route);
        }
        Ok((plan, parent, preset.local_only, parts))
    }
    pub fn draft_preview(
        &self,
        call: Id,
        parent: Option<Id>,
        preset: &Preset,
        live: &Observations,
    ) -> Result<Vec<Part>> {
        self.preview_including(call, parent, preset, live, None)
    }
    /// Optional unsent text, attachment count and send time. Use ephemeral
    /// negative IDs so preview never reads draft bytes or allocates DB rows.
    pub fn preview_including(
        &self,
        call: Id,
        parent: Option<Id>,
        preset: &Preset,
        live: &Observations,
        pending: Option<(String, usize, i64)>,
    ) -> Result<Vec<Part>> {
        Ok(self
            .assemble_branch(call, parent, preset, live, pending)?
            .parts)
    }
    fn assemble_branch(
        &self,
        call: Id,
        parent: Option<Id>,
        preset: &Preset,
        live: &Observations,
        pending: Option<(String, usize, i64)>,
    ) -> Result<Assembly> {
        let files = pending.as_ref().map_or(0, |(_, count, _)| *count);
        let input = if pending.is_some() { Some(-1) } else { parent };
        if files > 128 {
            return Err(Error::Invalid("Too many draft attachments"));
        }
        let (context, live) =
            self.prompt_context(call, parent, preset, live, pending.map(|(s, _, t)| (s, t)))?;

        // Ranges apply to visible branch positions, which can change on
        // retry or after an edit. Never pay for a request missing its input.
        if let Some(id) = input
            && !context
                .iter()
                .rev()
                .any(|item| matches!(item, ContextItem::Line(m) if m.id == id))
            && (id == -1 || self.message(id)?.role == Role::User)
        {
            return Err(Error::Invalid(
                "The current user message is hidden. Check its visibility and history ranges.",
            ));
        }

        // Once we cross this exact message on the backwards pass,
        // parent media also needs to meet its source call's retention
        // policy. Look it up again on every send, retry and preview.
        let inherited = context.iter().rev().find_map(|item| match item {
            ContextItem::Line(m) if m.conversation != call => Some((m.id, m.conversation)),
            _ => None,
        });
        let anchors = context
            .iter()
            .filter_map(|i| match i {
                ContextItem::Line(m) if m.role == Role::Assistant => Some(m.id),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut stmt=self.0.prepare_cached("SELECT anchor,c.title,s.status,s.summary FROM json_each(?) j JOIN sidequest s ON s.anchor=j.value JOIN conversation c ON c.id=s.child WHERE s.child<>?")?;
        let mut statuses=stmt.query_map(params![encode(&anchors)?,call],|r|{
            let title:String=r.get(1)?;
            let status=if r.get::<_,String>(2)?=="ended"{"Ended"}else{"InProgress"};
            let summary=r.get::<_,Option<String>>(3)?.map(|s|format!("\n{s}")).unwrap_or_default();
            Ok((r.get::<_,Id>(0)?,format!("<sidequest-status>\n[Sidequest: {title} {status}]{summary}\n</sidequest-status>")))
        })?.collect::<rusqlite::Result<std::collections::HashMap<_,_>>>()?;
        let mut history = vec![];
        for p in portable(
            context
                .into_iter()
                .filter(|i| !matches!(i, ContextItem::Checkpoint { .. }))
                .collect(),
        ) {
            let status = p.original.and_then(|id| statuses.remove(&id));
            history.push(p);
            if let Some(status) = status {
                history.push(Part::plain(Role::System, status));
            }
        }
        self.expand_history(&mut history)?;
        self.link_media(&mut history, live.attachment_expiry, inherited)?;
        if let Some(draft) = history.iter_mut().find(|p| p.original == Some(-1)) {
            draft.attachments = vec![-1; files];
        }
        preset.compile(&history, &live)
    }
    pub fn preview(&self, call: Id, source: Source, live: &Observations) -> Result<Vec<Part>> {
        Ok(self.resolve(call, source, live)?.3.parts)
    }
    pub fn begin(
        &mut self,
        call: Id,
        source: Source,
        live: &Observations,
        stamp: i64,
    ) -> Result<Attempt> {
        self.begin_with_tools(call, source, live, stamp, Default::default())
    }

    pub fn begin_with_tools(
        &mut self,
        call: Id,
        source: Source,
        live: &Observations,
        stamp: i64,
        owners: std::collections::BTreeMap<String, u64>,
    ) -> Result<Attempt> {
        self.accept_turn(
            call,
            AcceptedInput::Existing(source),
            live,
            stamp,
            Offered {
                owners,
                definitions: None,
                generation: Default::default(),
            },
            |_| Ok(()),
        )
        .map(|(a, _)| a)
    }
    /// Prepare a complete, immutable request before committing the user line
    /// or edited branch. The closure encodes only. Submit after commit.
    pub fn accept_turn<T>(
        &mut self,
        call: Id,
        input: AcceptedInput<'_>,
        live: &Observations,
        stamp: i64,
        tools: Offered,
        prepare: impl FnOnce(&Attempt) -> Result<T>,
    ) -> Result<(Attempt, T)> {
        let tx = self.0.unchecked_transaction()?;
        let copy_files = !matches!(input, AcceptedInput::EditTextOnly(..));
        let resolve_input = |parent: Option<Id>, text: &str| -> Result<String> {
            if !text.contains("{{") {
                return Ok(text.to_owned());
            }
            let revision = self.0.query_row(
                "SELECT revision FROM binding WHERE conversation=?",
                [call],
                |r| r.get(0),
            )?;
            self.resolve_user_text(call, parent, &self.inspect(revision)?, text, live, stamp)
        };
        let source = match input {
            AcceptedInput::Composer(draft)
            | AcceptedInput::Queued(_, draft)
            | AcceptedInput::New(draft) => {
                let text = resolve_input(self.selected(call)?, &draft.text)?;
                match input {
                    AcceptedInput::Composer(_) => composer::consume(&tx, call, None)?,
                    AcceptedInput::Queued(turn, _) => composer::consume(&tx, call, Some(turn))?,
                    _ => {}
                }
                self.add_input(call, &text, &draft.files, stamp)?;
                Source::Selected
            }
            AcceptedInput::Edit(id, text) | AcceptedInput::EditTextOnly(id, text) => {
                let old = self.message(id)?;
                if old.conversation != call || old.role != Role::User {
                    return Err(Error::Invalid("Invalid user edit"));
                }
                let text = resolve_input(old.parent, text)?;
                if text.trim().is_empty() {
                    return Err(Error::Invalid("Invalid user edit"));
                }
                let new = insert(
                    &tx,
                    call,
                    old.parent,
                    &Line {
                        role: old.role,
                        speaker: old.speaker.as_deref(),
                        name: &old.name,
                        text: &text,
                        stamp,
                    },
                )?;
                if copy_files {
                    tx.execute(
                        "INSERT INTO attached SELECT ?,attachment FROM attached WHERE message=?",
                        params![new, id],
                    )?;
                }
                select(&tx, call, Some(new))?;
                Source::Selected
            }
            AcceptedInput::Existing(source) => source,
        };
        let Offered {
            owners,
            definitions,
            generation,
        } = tools;
        if owners.contains_key("speak") || owners.values().any(|v| sql_id(*v).is_err()) {
            return Err(Error::Invalid("invalid tool owner"));
        }
        let (
            plan,
            parent,
            local_only,
            Assembly {
                parts,
                prompts,
                selection,
            },
        ) = self.resolve(call, source, live)?;
        generation.check_for(&plan.route)?;
        let media = self.freeze_media(&parts, generation.text_only)?;

        let reply = insert(
            &tx,
            call,
            parent,
            &Line {
                role: Role::Assistant,
                speaker: Some(&plan.speaker),
                name: &plan.display,
                text: "",
                stamp,
            },
        )?;
        select(&tx, call, Some(reply))?;
        tx.execute(
            "INSERT INTO turn(reply,revision,route,offered,generation,selection) VALUES(?,?,?,?,?,?)",
            params![
                reply,
                plan.revision,
                encode(&plan.route)?,
                definitions.as_ref().map(encode).transpose()?,
                encode(&generation)?, encode(&selection)?
            ],
        )?;
        let turn = tx.last_insert_rowid();
        tx.execute("INSERT INTO request(turn) VALUES(?)", [turn])?;
        let request = tx.last_insert_rowid();
        let a = Attempt {
            observation: None,
            generation,
            private: Default::default(),
            turn,
            request,
            reply,
            plan,
            local_only,
            parts,
            prompts: std::sync::Arc::new(prompts),
            prior: String::new(),
            media: std::sync::Arc::new(media),
            owners,
        };
        let prepared = prepare(&a)?;
        tx.commit()?;
        Ok((a, prepared))
    }

    pub fn selected_prompts(&self, reply: Id) -> Result<Option<Vec<crate::prompt::AppliedPrompt>>> {
        Rows(&self.0).selected_prompts(reply)
    }
    pub fn offered_tools(&self, reply: Id) -> Result<Option<Value>> {
        Rows(&self.0).offered_tools(reply)
    }
    /// Visit only confirmed actions on the selected path. Join the original
    /// offer *after* filtering speech and unconfirmed effects. Neither opening
    /// the panel nor checking a click loads every message, attachment or offer.
    pub fn replay_candidates(
        &self,
        call: Id,
        reply: Id,
        mut visit: impl FnMut(ReplayCandidate),
    ) -> Result<()> {
        let mut stmt = self.0.prepare_cached(
            "WITH RECURSIVE path(id,parent,hidden) AS (
                SELECT m.id,m.parent,m.hidden FROM conversation c
                JOIN message m ON m.id=c.selected
                WHERE c.id=? AND c.selected=? AND NOT m.hidden
                UNION ALL
                SELECT m.id,m.parent,m.hidden FROM path p JOIN message m ON m.id=p.parent
            )
            SELECT p.id,e.id,j.value->>'package',j.value->>'$.tool.name',e.arguments
            FROM path p CROSS JOIN turn t ON t.reply=p.id
            CROSS JOIN request r ON r.turn=t.id CROSS JOIN effect e ON e.request=r.id
            CROSS JOIN json_each(t.offered) j
            WHERE NOT p.hidden AND e.state='confirmed' AND e.owner IS NOT NULL
              AND j.type='object' AND j.value->>'$.tool.replayable'=1
              AND coalesce(j.value->>'exposed',j.value->>'$.tool.name')=e.name
              AND j.value->>'activation'=e.owner",
        )?;
        let mut rows = stmt.query(params![call, reply])?;
        while let Some(row) = rows.next()? {
            visit(ReplayCandidate {
                reply: row.get(0)?,
                id: row.get(1)?,
                package: row.get(2)?,
                tool: row.get(3)?,
                arguments: decode(&row.get::<_, String>(4)?)?,
            });
        }
        Ok(())
    }

    /// Match exactly the exposed name and request. A later preset may
    /// map the same spelling to a different activation or package.
    pub fn pending_actions(&self, request: Id, exposed: &str) -> Result<Vec<u64>> {
        Ok(self.0.prepare_cached("SELECT id FROM effect WHERE request=? AND name=? AND owner IS NOT NULL AND state IN ('proposed','dispatched')")?
            .query_map(params![request, exposed], |row|row.get::<_,Id>(0).map(|id|id as u64))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn checkpoint(&mut self, a: &Attempt, stream: &Stream) -> Result<()> {
        self.checkpoint_visible(a, stream, stream.partial())
    }
    pub fn checkpoint_visible(
        &mut self,
        a: &Attempt,
        stream: &Stream,
        visible: &str,
    ) -> Result<()> {
        self.checkpoint_progress(
            a,
            stream,
            &Progress {
                displayed: visible.into(),
                ..Default::default()
            },
        )
    }

    /// Streaming can already have a voiced prefix. The decoded provider
    /// fragments are evidence of intent, never evidence of presentation.
    pub fn checkpoint_progress(
        &mut self,
        a: &Attempt,
        stream: &Stream,
        progress: &Progress,
    ) -> Result<()> {
        let tx = self.0.transaction()?;
        let checkpoint = (!progress.displayed.is_empty())
            .then(|| encode(progress))
            .transpose()?;
        Received::from_stream(stream).record(
            &tx,
            a,
            "running",
            Some(&progress.displayed),
            checkpoint.as_deref(),
        )?;
        set_reply(&tx, a, &progress.displayed)?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve every owner before recording any eligible intent. An unavailable
    /// owner invalidates the whole batch, but the generated text stays inspectable.
    pub fn finish(&mut self, a: &Attempt, r: Response) -> Result<Vec<Intent>> {
        self.finish_response(a, &r, None, None)
    }
    /// Flush the received dialogue when a provider fails after playback
    /// started. Commit the final visible line and the last measured prefix
    /// together. Never use a replay's evidence or create an intent here.
    pub fn finish_failure(&mut self, a: &Attempt, r: &Response, progress: &Progress) -> Result<()> {
        if matches!(
            r.terminal,
            crate::chat::Terminal::Complete | crate::chat::Terminal::Calls
        ) || !r.calls.is_empty()
        {
            return Err(Error::Invalid("expected a failed request"));
        }
        self.finish_response(a, r, None, Some(progress))?;
        Ok(())
    }
    fn finish_response(
        &mut self,
        a: &Attempt,
        r: &Response,
        defer: Option<&str>,
        interrupted: Option<&Progress>,
    ) -> Result<Vec<Intent>> {
        let tx = self.0.transaction()?;
        let pending = Self::record_response(&tx, a, r, defer, interrupted)?;
        tx.commit()?;
        Ok(pending)
    }
    fn record_response(
        tx: &Connection,
        a: &Attempt,
        r: &Response,
        defer: Option<&str>,
        interrupted: Option<&Progress>,
    ) -> Result<Vec<Intent>> {
        let owners: Option<Vec<_>> = r
            .calls
            .iter()
            .map(|c| a.owners.get(&c.name).copied())
            .collect();
        let state = if owners.is_none() {
            "unavailable".to_owned()
        } else {
            format!("{:?}", r.terminal).to_lowercase()
        };
        let received = r.failed_dialogue();
        let deferred = defer.filter(|_| owners.is_some());
        let shown = if deferred.is_some() {
            Some("")
        } else {
            received.as_deref()
        };

        let checkpoint = if let Some(line) = deferred {
            leading_progress(tx, a, line)?
        } else if !matches!(
            r.terminal,
            crate::chat::Terminal::Complete | crate::chat::Terminal::Calls
        ) && !shown.unwrap_or(&r.text).is_empty()
        {
            let mut p = match interrupted {
                Some(latest) => latest.clone(),
                None => {
                    let saved: Option<String> = tx.query_row(
                        "SELECT delivery FROM request WHERE id=? AND state='running'",
                        [a.request],
                        |row| row.get(0),
                    )?;
                    saved
                        .as_deref()
                        .map(decode)
                        .transpose()?
                        .unwrap_or_default()
                }
            };
            p.interrupted = true;
            p.flush(shown.unwrap_or(&r.text).to_owned());
            Some(encode(&p)?)
        } else {
            None
        };
        Received::from_response(r, r.calls.is_empty()).record(
            tx,
            a,
            &state,
            shown,
            checkpoint.as_deref(),
        )?;
        set_reply(tx, a, shown.unwrap_or(&r.text))?;
        let mut pending = vec![];
        if let Some(owners) = owners {
            for (call, activation) in r.calls.iter().zip(owners) {
                tx.execute("INSERT INTO effect(request,external_id,owner,name,arguments) VALUES(?,?,?,?,?)",
                    params![a.request,call.id,sql_id(activation)?,call.name,encode(&call.args)?])?;
                pending.push(Intent {
                    id: tx.last_insert_rowid() as u64,
                    activation,
                    scene: None,
                });
            }
        }
        Ok(pending)
    }
    /// The one-pair stage needs only the last round's attribution. Full
    /// fragments, tool steps, usage and delivery are for explicit inspection.
    pub fn attribution(&self, reply: Id) -> Result<Option<Attribution>> {
        Ok(self.0.prepare_cached(
            "SELECT t.revision,coalesce(nullif(q.provider,''),json_extract(t.route,'$.provider')),
                coalesce(nullif(q.model,''),json_extract(t.route,'$.model')),q.state
             FROM turn t JOIN request q ON q.turn=t.id WHERE t.reply=? ORDER BY q.id DESC LIMIT 1")?
             .query_row([reply],|row|Ok(Attribution{revision:row.get(0)?,provider:row.get(1)?,model:row.get(2)?,state:row.get(3)?})).optional()?)
    }
    pub fn provenance(&self, reply: Id) -> Result<Vec<Provenance>> {
        Rows(&self.0).provenance(reply)
    }
    pub fn effects(&self, reply: Id) -> Result<Vec<RecordedEffect>> {
        Rows(&self.0).effects(reply)
    }
    fn effects_for(
        &self,
        replies: &[Id],
    ) -> Result<std::collections::HashMap<Id, Vec<RecordedEffect>>> {
        Rows(&self.0).effects_for(replies)
    }
    pub fn dispatch(&mut self, a: Action) -> Result<()> {
        self.issue(a).map(drop)
    }
    /// Read the authorized command and journal its exact token in the same
    /// transaction. A failed read/commit leaves the proposal at the head.
    fn issue(&mut self, action: Action) -> Result<Dispatch> {
        let tx = self.0.transaction()?;
        let (name, raw): (String,String) = tx.query_row(
            "UPDATE effect SET state='dispatched', dispatch_key=? WHERE id=? AND state='proposed' AND owner=?
            AND request IN (SELECT id FROM request WHERE turn=?) RETURNING name, arguments",
            params![encode(&action)?,sql_id(action.id)?,sql_id(action.activation)?,sql_id(action.batch.turn)?],
            |row| Ok((row.get(0)?,row.get(1)?)),
        ).optional()?.ok_or(Error::Invalid("record missing or stale"))?;
        let args = decode(&raw)?;
        tx.commit()?;
        Ok(Dispatch { action, name, args })
    }
    pub fn settle(&mut self, a: Action, outcome: Outcome, result: Option<&str>) -> Result<()> {
        let (from, to) = match outcome {
            Outcome::Skipped(Failure::Stop | Failure::Interrupted) => ("proposed", "cancelled"),
            Outcome::Skipped(_) => ("proposed", "skipped"),
            Outcome::Unknown(_) => ("dispatched", "unknown"),
            Outcome::Confirmed => ("dispatched", "confirmed"),
            Outcome::Failed => ("dispatched", "failed"),
        };
        changed(self.0.execute(
            "UPDATE effect SET state=?,result=? WHERE id=? AND state=? AND owner=?
            AND request IN (SELECT id FROM request WHERE turn=?)
            AND (state<>'dispatched' OR dispatch_key=?)",
            params![
                to,
                result,
                sql_id(a.id)?,
                from,
                sql_id(a.activation)?,
                sql_id(a.batch.turn)?,
                encode(&a)?
            ],
        )?)
    }
}

fn sql_id(n: u64) -> Result<Id> {
    Id::try_from(n).map_err(|_| Error::Invalid("out of range identifier"))
}

// A generated response is not the indexed transcript. Persist the raw
// fields together, then touch message and its FTS triggers only once with
// the delivered prefix (or the final text for a completed reply).
struct Received<'a> {
    generated: &'a str,
    model: Option<&'a str>,
    usage: Option<&'a Value>,
    provider: Option<&'a str>,
    fragments: Option<&'a std::collections::BTreeMap<u64, crate::chat::Fragment>>,
}
impl<'a> Received<'a> {
    fn from_stream(s: &'a Stream) -> Self {
        Self {
            generated: s.partial(),
            model: s.model(),
            usage: s.usage(),
            provider: s.provider(),
            fragments: Some(s.fragments()),
        }
    }
    fn from_response(r: &'a Response, keep_fragments: bool) -> Self {
        Self {
            generated: &r.text,
            model: r.model.as_deref(),
            usage: r.usage.as_ref(),
            provider: r.provider.as_deref(),
            fragments: keep_fragments.then_some(&r.fragments),
        }
    }
    fn record(
        self,
        db: &Connection,
        a: &Attempt,
        status: &str,
        shown: Option<&str>,
        delivery: Option<&str>,
    ) -> Result<()> {
        let fragments = self
            .fragments
            .filter(|v| !v.is_empty())
            .map(encode)
            .transpose()?;
        let charge = self
            .usage
            .and_then(|u| a.generation.charge(&a.route().protocol, u));
        // A newer usage report supersedes the whole estimate. It may
        // reveal cache hits we have no price for. Only a missing report
        // can retain both the earlier counts and their charge.
        changed(db.execute(
            "UPDATE request SET state=?1,body=?2,shown=?3,delivery=?4,fragments=?5,model=coalesce(?6,model),
                 usage=coalesce(?7,usage),provider=coalesce(?8,provider),
                 charge=CASE WHEN ?7 IS NULL THEN charge ELSE ?9 END
             WHERE id=?10 AND turn=?11 AND state='running'
               AND EXISTS (SELECT 1 FROM turn WHERE id=request.turn AND reply=?12)",
            params![
                status,
                self.generated,
                shown,
                delivery,
                fragments,
                self.model,
                self.usage.map(Value::to_string),
                self.provider,
                charge.as_ref().map(encode).transpose()?,
                a.request,
                a.turn,
                a.reply
            ],
        )?)
    }
}
// The terminal can arrive during a long pause or just before a crash.
// Transfer the last durable prefix to the first eligible line in the same
// transaction as the plan, without revealing the suffix or a later step.
fn leading_progress(db: &Connection, a: &Attempt, line: &str) -> Result<Option<String>> {
    let row:Option<(String,String)>=db.query_row(
        "SELECT shown,delivery FROM request WHERE id=? AND state='running' AND shown<>'' AND delivery IS NOT NULL",
        [a.request],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    Ok(row
        .filter(|(shown, _)| line.starts_with(shown))
        .map(|(_, delivery)| delivery))
}
fn set_reply(db: &Connection, a: &Attempt, visible: &str) -> Result<()> {
    db.execute(
        "UPDATE message SET body=?1 WHERE id=?2 AND body<>?1",
        params![append(&a.prior, visible), a.reply],
    )?;
    Ok(())
}
fn append(prior: &str, new: &str) -> String {
    match (prior.trim().is_empty(), new.trim().is_empty()) {
        (true, _) => new.to_owned(),
        (_, true) => prior.to_owned(),
        _ => format!("{prior}\n\n{new}"),
    }
}

mod input;
mod inspection;
pub use input::{DraftInput, InputQueue, Progress, Queued, SpeechCut};
pub use inspection::Inspection;
use inspection::Rows;
mod attachments;
mod delivery;
pub use delivery::{Delivery, Dispatch, Mode, PendingStop};
mod continuation;

/// Promote only the last checkpointed display prefix. The complete plan
/// stays inspectable and this never changes an action to eligible.
fn save_interrupted_line(db: &Connection, request: Id, effect: Option<Id>) -> Result<()> {
    let row: Option<(Id, String, String)> = db
        .query_row(
            "SELECT m.id,m.body,CASE WHEN ?2 IS NULL THEN q.delivery ELSE e.delivery END
         FROM request q JOIN turn t ON t.id=q.turn JOIN message m ON m.id=t.reply
         LEFT JOIN effect e ON e.request=q.id AND e.id=?2
         WHERE q.id=?1 AND ((?2 IS NULL AND q.shown='' AND q.delivery IS NOT NULL)
          OR (e.state='proposed' AND e.delivery IS NOT NULL))",
            params![request, effect],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((reply, prior, raw)) = row else {
        return Ok(());
    };
    let mut progress: Progress = decode(&raw)?;
    if progress.displayed.is_empty() || progress.interrupted {
        return Ok(());
    }
    progress.interrupted = true;
    if let Some(id) = effect {
        db.execute(
            "UPDATE effect SET delivery=? WHERE id=?",
            params![encode(&progress)?, id],
        )?;
    } else {
        db.execute(
            "UPDATE request SET delivery=?,shown=? WHERE id=?",
            params![encode(&progress)?, progress.displayed, request],
        )?;
    }
    changed(db.execute(
        "UPDATE message SET body=? WHERE id=?",
        params![append(&prior, &progress.displayed), reply],
    )?)
}

pub(super) fn recover_display(db: &Connection) -> Result<()> {
    // A still-streaming prefix is already in the readable message.
    // Mark it cut without appending its text a second time.
    db.execute(
        "UPDATE request SET delivery=json_set(delivery,'$.interrupted',json('true'))
        WHERE state='running' AND delivery IS NOT NULL",
        [],
    )?;
    let mut stmt=db.prepare("SELECT request,id FROM effect WHERE state='proposed' AND owner IS NULL AND delivery IS NOT NULL
        UNION ALL SELECT id,NULL FROM request WHERE shown='' AND delivery IS NOT NULL")?;
    let pending = stmt
        .query_map([], |r| Ok((r.get::<_, Id>(0)?, r.get::<_, Option<Id>>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (request, effect) in pending {
        save_interrupted_line(db, request, effect)?;
    }
    Ok(())
}
