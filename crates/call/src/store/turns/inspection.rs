//! Inspect a single generation on a single WAL snapshot. The call owner
//! and the worker share queries, never a SQLite connection.
use super::*;
use std::sync::{Arc, atomic::AtomicBool};

pub struct Inspection {
    pub attempts: Vec<Provenance>,
    pub effects: Vec<RecordedEffect>,
    pub preset: Preset,
    pub selected: Option<Vec<crate::prompt::AppliedPrompt>>,
    pub offered: Option<Value>,
}

impl Reader {
    /// The two history-derived intervals depend on visibility, branch
    /// ancestry and sidequest activity. Sample them together off the writer.
    pub fn branch_intervals(
        &self,
        call: Id,
        parent: Option<Id>,
        preset: &Preset,
        cancel: Arc<AtomicBool>,
    ) -> Result<[String; 2]> {
        self.with_snapshot(cancel, |db, _| {
            let (_, mut live) =
                db.prompt_context(call, parent, preset, &Observations::default(), None)?;
            Ok(["idle", "idle_sq"].map(|name| live.values.remove(name).unwrap_or_default()))
        })
    }

    /// Resolve an editor draft against its captured branch and live values.
    /// Only attachment counts cross this boundary. The selected connection
    /// and turn state are never mutated.
    pub fn preview_draft(
        &self,
        call: Id,
        parent: Option<Id>,
        preset: &Preset,
        live: &Observations,
        pending: Option<(String, usize, i64)>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Vec<Part>> {
        self.with_snapshot(cancel, |db, cancelled| {
            let extras = if let Some((raw, count, at)) = pending {
                let text = db.resolve_user_text(call, parent, preset, &raw, live, at)?;
                Some((text, count, at))
            } else {
                None
            };
            if cancelled() {
                return Err(Error::Cancelled);
            }
            db.preview_including(call, parent, preset, live, extras)
        })
    }
    pub fn inspect_turn(&self, reply: Id, cancel: Arc<AtomicBool>) -> Result<Option<Inspection>> {
        self.snapshot(cancel, |db, cancelled| {
            let rows = Rows(db);
            let attempts = rows.provenance(reply)?;
            let Some(first) = attempts.first() else {
                return Ok(None);
            };
            let preset = rows.inspect(first.plan.revision)?;
            if cancelled() {
                return Err(Error::Cancelled);
            }
            Ok(Some(Inspection {
                preset,
                attempts,
                effects: rows.effects(reply)?,
                selected: rows.selected_prompts(reply)?,
                offered: rows.offered_tools(reply)?,
            }))
        })
    }
}
pub(super) struct Rows<'a>(pub(super) &'a Connection);
impl Rows<'_> {
    pub(super) fn inspect(&self, revision: Id) -> Result<Preset> {
        let doc: String = self.0.query_row(
            "SELECT document FROM revision WHERE id=?",
            [revision],
            |r| r.get(0),
        )?;
        decode(&doc)
    }
    pub(super) fn selected_prompts(
        &self,
        reply: Id,
    ) -> Result<Option<Vec<crate::prompt::AppliedPrompt>>> {
        self.0
            .query_row("SELECT selection FROM turn WHERE reply=?", [reply], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten()
            .map(|s| decode(&s))
            .transpose()
    }
    pub(super) fn offered_tools(&self, reply: Id) -> Result<Option<Value>> {
        self.0
            .query_row("SELECT offered FROM turn WHERE reply=?", [reply], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten()
            .map(|s| decode(&s))
            .transpose()
    }
    pub(super) fn provenance(&self, reply: Id) -> Result<Vec<Provenance>> {
        let mut stmt=self.0.prepare("SELECT t.revision,t.route,m.speaker,m.name,q.state,q.model,q.usage,q.id,q.body,q.fragments,q.steer,q.delivery,t.generation,q.provider,q.charge,
            (SELECT json_group_array(json_array(r.task,r.outcome) ORDER BY r.rowid) FROM task_report r WHERE r.request=q.id)
            FROM turn t JOIN request q ON q.turn=t.id JOIN message m ON m.id=t.reply WHERE t.reply=? ORDER BY q.id")?;
        let mut rows = stmt.query([reply])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let route: String = r.get(1)?;
            let usage: Option<String> = r.get(6)?;
            out.push(Provenance {
                generation: r
                    .get::<_, Option<String>>(12)?
                    .as_deref()
                    .map(decode)
                    .transpose()?,
                provider: r.get(13)?,
                charge: r
                    .get::<_, Option<String>>(14)?
                    .as_deref()
                    .map(decode)
                    .transpose()?,
                plan: Plan {
                    revision: r.get(0)?,
                    route: decode(&route)?,
                    // A legacy message can have a display name but no
                    // author ID. Leave that ID unknown. An empty speaker
                    // cannot be rebound to a live turn.
                    speaker: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    display: r.get(3)?,
                },
                state: r.get(4)?,
                model: r.get(5)?,
                usage: usage.as_deref().map(decode).transpose()?,
                request: r.get(7)?,
                generated: r.get(8)?,
                tasks: decode(&r.get::<_, String>(15)?)?,
                fragments: r
                    .get::<_, Option<String>>(9)?
                    .as_deref()
                    .map(decode)
                    .transpose()?
                    .unwrap_or_default(),
                steer: r.get(10)?,
                delivery: r
                    .get::<_, Option<String>>(11)?
                    .as_deref()
                    .map(decode)
                    .transpose()?,
            });
        }
        Ok(out)
    }
    pub(super) fn effects(&self, reply: Id) -> Result<Vec<RecordedEffect>> {
        Ok(self
            .effects_for(&[reply])?
            .remove(&reply)
            .unwrap_or_default())
    }
    pub(super) fn effects_for(
        &self,
        replies: &[Id],
    ) -> Result<std::collections::HashMap<Id, Vec<RecordedEffect>>> {
        let mut stmt=self.0.prepare_cached("SELECT e.id,e.external_id,e.name,e.arguments,e.state,e.result,e.request,e.delivery,t.reply
            FROM json_each(?) j JOIN turn t ON t.reply=j.value JOIN request q ON q.turn=t.id JOIN effect e ON e.request=q.id
            ORDER BY e.request,e.id")?;
        let mut rows = stmt.query([encode(&replies)?])?;
        let mut out = std::collections::HashMap::<Id, Vec<RecordedEffect>>::new();
        while let Some(r) = rows.next()? {
            let args: String = r.get(3)?;
            out.entry(r.get(8)?).or_default().push(RecordedEffect {
                id: r.get(0)?,
                external_id: r.get(1)?,
                name: r.get(2)?,
                arguments: decode(&args)?,
                state: r.get(4)?,
                result: r.get(5)?,
                request: r.get(6)?,
                delivery: r
                    .get::<_, Option<String>>(7)?
                    .as_deref()
                    .map(decode)
                    .transpose()?,
            });
        }
        Ok(out)
    }
}
