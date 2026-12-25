//! One host controller for a live lane. Flush terminal reports before the next
//! dispatch. No database operations are performed by the audio callback.
use super::*;
use crate::{
    chat::Terminal,
    lane::{Batch, Clip, Event, Lane},
    speech::sanitize,
};
use std::collections::HashMap;

/// A command can be moved to an executor only after the durable
/// dispatch record. Retrying the result never reconstructs this value.
pub struct Dispatch {
    pub action: Action,
    pub name: String,
    pub args: Value,
}
#[derive(Clone, Copy)]
pub enum Mode {
    Deferred { speech: bool },
    Ordered,
}

struct Script {
    request: Id,
    lines: Vec<(Option<Id>, String)>,
}

pub struct Delivery {
    lane: Lane,
    scripts: HashMap<Batch, Script>,
    progress: Option<(Clip, Progress)>,
}
impl Delivery {
    pub fn new(session: u64) -> Self {
        Self {
            lane: Lane::new(session),
            progress: None,
            scripts: HashMap::new(),
        }
    }
    pub fn activate(&mut self, owner: u64) {
        self.lane.activate(owner)
    }
    pub(crate) fn withdraw(&mut self, db: &mut Store, actions: &[u64]) -> Result<()> {
        self.lane.withdraw(actions);
        self.flush(db)
    }
    pub fn revoke(&mut self, db: &mut Store, owner: u64) -> Result<()> {
        self.lane.revoke(owner);
        self.flush(db)
    }
    /// r has passed the adapter's frozen argument schema. Resolve all owners
    /// against the original turn, then recheck their liveness in the lane.
    pub fn accept(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        mut r: Response,
        mode: Mode,
        deadline: u64,
    ) -> Result<Option<Batch>> {
        self.admit(db, a, &mut r, mode, deadline, None)
    }
    /// Keep the terminal owned by the controller until storage admits it.
    pub(crate) fn admit(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        r: &mut Response,
        mode: Mode,
        deadline: u64,
        preview_failure: Option<Failure>,
    ) -> Result<Option<Batch>> {
        self.flush(db)?;
        // A retryable write error must never leave a finished request
        // without its lane, or a lane with an uncommitted request.
        let tx = db.0.transaction()?;
        let mut lines = vec![];
        let reserve = match mode {
            Mode::Deferred { .. } => {
                let spoken = sanitize(r.text());
                let terminal = r.terminal();
                let has_calls = !r.calls().is_empty();
                let defer =
                    !spoken.is_empty() && matches!(terminal, Terminal::Calls | Terminal::Complete);
                let mut intents =
                    Store::record_response(&tx, a, r, defer.then_some(&spoken), None)?;
                if !matches!(terminal, Terminal::Calls | Terminal::Complete)
                    || (has_calls && intents.is_empty())
                {
                    tx.commit()?;
                    return Ok(None);
                }
                if let Some(reason) = preview_failure {
                    // A failed provisional utterance is already known
                    // before terminal admission. Never enqueue its tools.
                    tx.execute("UPDATE effect SET state='skipped',result=? WHERE request=? AND state='proposed'",
                        params![format!("{reason:?}"),a.request])?;
                    intents.clear();
                }
                if !spoken.is_empty() {
                    lines.push((None, spoken));
                }
                if lines.is_empty() && intents.is_empty() {
                    tx.commit()?;
                    return Ok(None);
                }
                self.lane
                    .deferred(a.turn as u64, lines.len() as u16, &intents, deadline)
            }
            Mode::Ordered => {
                if r.terminal() != Terminal::Calls {
                    r.require_ordered();
                    Store::record_response(&tx, a, r, None, None)?;
                    tx.commit()?;
                    return Ok(None);
                }
                let valid = r.text.trim().is_empty()
                    && r.calls.iter().all(|c| {
                        if c.name == "speak" {
                            c.args.as_object().is_some_and(|m| m.len() == 1)
                                && c.args["text"]
                                    .as_str()
                                    .is_some_and(|s| !sanitize(s).is_empty())
                        } else {
                            a.owners.contains_key(&c.name)
                        }
                    });
                let mut prefix =
                    if valid && let Some(first) = r.calls.first().filter(|c| c.name == "speak") {
                        leading_progress(&tx, a, &sanitize(first.args["text"].as_str().unwrap()))?
                    } else {
                        None
                    };
                Received::from_response(r, !valid).record(
                    &tx,
                    a,
                    if valid { "calls" } else { "invalid" },
                    None,
                    None,
                )?;
                set_reply(&tx, a, &r.text)?;
                if !valid {
                    tx.commit()?;
                    return Ok(None);
                }
                let mut steps = vec![];
                for c in &r.calls {
                    let owner = a.owners.get(&c.name).copied();
                    tx.execute("INSERT INTO effect(request,external_id,owner,name,arguments,delivery) VALUES(?,?,?,?,?,?)",
                        params![a.request,c.id,owner.map(sql_id).transpose()?,c.name,encode(&c.args)?,prefix.take()])?;
                    let id = tx.last_insert_rowid();
                    if owner.is_none() {
                        lines.push((Some(id), sanitize(c.args["text"].as_str().unwrap())));
                    }
                    steps.push(owner.map(|activation| Intent {
                        id: id as u64,
                        activation,
                        scene: None,
                    }));
                }
                self.lane.ordered(a.turn as u64, &steps, deadline)
            }
        };
        let Ok(slot) = reserve else {
            tx.execute("UPDATE effect SET state='skipped',result='lane rejected' WHERE request=? AND state='proposed'",[a.request])?;
            tx.commit()?;
            if matches!(reserve, Err(crate::lane::Rejected::InvalidOwner)) {
                return Err(Error::PermissionExpired);
            }
            return Err(Error::Invalid("delivery reservation rejected"));
        };
        tx.commit()?;
        let batch = slot.commit();
        self.scripts.insert(
            batch,
            Script {
                request: a.request,
                lines,
            },
        );
        self.flush(db)?;
        Ok(Some(batch))
    }
    pub fn speech(&self) -> Option<(Clip, &str)> {
        if self.lane.paused() {
            return None;
        }
        self.current_line()
    }
    pub(crate) fn following_speech(&self, current: Clip) -> Option<(Clip, &str)> {
        if !self.lane.pending().is_empty() {
            return None;
        }
        let c = self.lane.following_speech(current)?;
        Some((
            c,
            &self.scripts.get(&c.batch)?.lines.get(c.index as usize)?.1,
        ))
    }
    pub(crate) fn current_line(&self) -> Option<(Clip, &str)> {
        if !self.lane.pending().is_empty() {
            return None;
        }
        let c = self.lane.current()?;
        Some((
            c,
            &self.scripts.get(&c.batch)?.lines.get(c.index as usize)?.1,
        ))
    }
    pub fn submitted(&mut self, db: &mut Store, c: Clip, end: u64) -> Result<bool> {
        let accepted = self.lane.submitted(c, end);
        self.flush(db)?;
        Ok(accepted)
    }
    pub fn omit(&mut self, db: &mut Store, c: Clip, why: Failure) -> Result<bool> {
        let accepted = self.lane.omit(c, why);
        self.flush(db)?;
        Ok(accepted)
    }
    /// Keep the cut and its dependent cancellations in the same retryable
    /// transaction. The last periodic checkpoint may never have succeeded.
    pub(crate) fn fail_speech(
        &mut self,
        db: &mut Store,
        c: Clip,
        why: Failure,
        progress: &Progress,
    ) -> Result<bool> {
        if self.current() != Some(c) || !self.lane.omit(c, why) {
            return Ok(false);
        }
        if c.batch.turn != 0 && !progress.displayed.is_empty() {
            self.progress = Some((c, progress.clone()));
        }
        self.flush(db)?;
        Ok(true)
    }
    pub fn pause(&mut self, db: &mut Store, paused: bool, now: u64) -> Result<()> {
        self.lane.pause(paused, now);
        self.flush(db)
    }
    /// Stop a generating turn as well as queued playback in this session.
    pub fn interrupt(&mut self, db: &mut Store, a: &Attempt, stream: &Stream) -> Result<()> {
        let current = self.current_line().map(|(c, _)| c);
        self.cut(db, a, stream, current, Progress::default(), None)
            .map(|_| ())
    }
    // The lane can advance before the last presentation write succeeds.
    // Never use the previous caption as progress on a still-unseen step.
    fn interrupted_line(&self, request: Id, playing: Option<Clip>) -> Option<Option<Id>> {
        let clip = playing.filter(|c| self.current() == Some(*c))?;
        let script = self.scripts.get(&clip.batch)?;
        (script.request == request).then(|| script.lines[clip.index as usize].0)
    }
    pub fn cut(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        stream: &Stream,
        playing: Option<Clip>,
        progress: Progress,
        steer: Option<&DraftInput>,
    ) -> Result<Option<Attempt>> {
        self.flush(db)?;
        let current = self.interrupted_line(a.request, playing);
        let next = db.cut(a, stream, current, progress, steer)?;
        self.lane.cancel_turn(a.turn as u64, Failure::Interrupted);
        // Already journaled in the same transaction as the steer/stop.
        for event in self.lane.events() {
            if let Event::Drained(key) = event {
                self.scripts.remove(&key);
            }
        }
        Ok(next)
    }
    pub(crate) fn detach(
        &mut self,
        attempt: Attempt,
        stream: Stream,
        playing: Option<Clip>,
        progress: Progress,
        withdrawn: Option<Action>,
    ) -> PendingStop {
        let turn = attempt.turn as u64;
        let current = self.interrupted_line(attempt.request, playing);
        let pending_delivery = self.progress.take_if(|(c, _)| c.batch.turn == turn);
        let events = self.lane.detach_turn(turn);
        let scripts = self.scripts.extract_if(|key, _| key.turn == turn).collect();
        PendingStop {
            attempt,
            stream,
            current,
            progress,
            withdrawn,
            events,
            scripts,
            pending_delivery,
        }
    }
    pub fn idle(&self) -> bool {
        self.lane.idle()
    }
    pub fn paused(&self) -> bool {
        self.lane.paused()
    }
    pub fn current(&self) -> Option<Clip> {
        self.lane.current()
    }
    pub fn active(&self, batch: Batch) -> bool {
        self.scripts.contains_key(&batch)
    }
    pub(crate) fn can_claim(&self, action: Action, now: u64) -> bool {
        self.lane.can_claim(action, now)
    }
    pub(crate) fn record_withdrawal(&mut self, db: &mut Store, action: Action) -> Result<()> {
        // A deadline or revocation may still owe its 'dispatched' ->
        // 'unknown' write. Commit that first, then correct the outcome
        // with the local executor's proof that it never ran.
        self.flush(db)?;
        db.withdraw_dispatch(action)?;
        Ok(())
    }
    pub(crate) fn watch_progress(&mut self, batch: Batch, window: u64) {
        self.lane.watch_progress(batch, window)
    }
    pub(crate) fn progressed(&mut self, clip: Clip) {
        self.lane.progressed(clip)
    }
    pub(crate) fn checkpoint(&self, db: &mut Store, c: Clip, p: &Progress) -> Result<()> {
        if c.batch.turn == 0 || self.current() != Some(c) || p.displayed.is_empty() {
            return Ok(());
        }
        let s = &self.scripts[&c.batch];
        if let Some(id) = s.lines[c.index as usize].0 {
            changed(db.0.execute(
                "UPDATE effect SET delivery=? WHERE id=? AND state='proposed'",
                params![encode(p)?, id],
            )?)
        } else {
            changed(db.0.execute(
                "UPDATE request SET delivery=? WHERE id=?",
                params![encode(p)?, s.request],
            )?)
        }
    }
    pub fn present(&mut self, db: &mut Store, c: Clip, now: u64, p: &Progress) -> Result<bool> {
        if self.current() != Some(c) || self.paused() {
            return Ok(false);
        }
        if !self.lane.submitted(c, now) {
            return Ok(false);
        }
        self.progress = Some((c, p.clone()));
        self.flush(db)?;
        Ok(true)
    }
    pub fn replay(&mut self, db: &mut Store, reply: Id) -> Result<Clip> {
        let message = db.message(reply)?;
        let text = sanitize(&message.text);
        if message.role != Role::Assistant || text.is_empty() {
            return Err(Error::Invalid("no replayable speech"));
        }
        self.audition(db, text)
    }
    pub(crate) fn audition(&mut self, db: &mut Store, text: String) -> Result<Clip> {
        let batch = self
            .lane
            .enqueue(0, 1, &[], u64::MAX)
            .map_err(|_| Error::Invalid("queue full"))?;
        self.scripts.insert(
            batch,
            Script {
                request: 0,
                lines: vec![(None, text)],
            },
        );
        self.flush(db)?;
        Ok(Clip { batch, index: 0 })
    }
    /// Stop playback only when no generation is pending.
    pub fn stop(&mut self, db: &mut Store) -> Result<()> {
        self.lane.stop(Failure::Stop);
        self.flush(db)
    }
    pub fn tick(&mut self, db: &mut Store, now: u64) -> Result<()> {
        self.lane.advance(now);
        self.flush(db)
    }
    pub fn dispatch(&mut self, db: &mut Store, now: u64) -> Result<Option<Action>> {
        Ok(self.dispatch_command(db, now)?.map(|c| c.action))
    }
    pub(crate) fn dispatch_command(
        &mut self,
        db: &mut Store,
        now: u64,
    ) -> Result<Option<Dispatch>> {
        self.tick(db, now)?;
        let mut command = None;
        self.lane.dispatch(now, |a| {
            command = Some(db.issue(a)?);
            Ok::<(), Error>(())
        })?;
        self.flush(db)?;
        Ok(command)
    }
    pub fn observe(
        &mut self,
        db: &mut Store,
        now: u64,
        action: Action,
        success: bool,
        result: &str,
    ) -> Result<bool> {
        self.tick(db, now)?;
        if !self.lane.awaiting(action) {
            db.confirm_late(action, success, result)?;
            return Ok(false);
        }
        db.settle(
            action,
            if success {
                Outcome::Confirmed
            } else {
                Outcome::Failed
            },
            Some(result),
        )?;
        self.lane.observe(action, success);
        self.flush(db)?;
        Ok(true)
    }

    // Keep the events for retry if any write fails. Explicit confirmations
    // were committed by observe before dependent work could be released.
    fn flush(&mut self, db: &mut Store) -> Result<()> {
        if self.lane.pending().is_empty() {
            return Ok(());
        }
        save_events(db, self.lane.pending(), &self.scripts, &self.progress)?;
        for e in self.lane.events() {
            if let Event::Presented(c) | Event::Cancelled(c, _) = e
                && self.progress.as_ref().is_some_and(|(clip, _)| *clip == c)
            {
                self.progress = None;
            }
            if let Event::Drained(key) = e {
                self.scripts.remove(&key);
            }
        }
        Ok(())
    }
}
fn save_events(
    db: &mut Store,
    pending: &[Event],
    scripts: &HashMap<Batch, Script>,
    progress: &Option<(Clip, Progress)>,
) -> Result<()> {
    if !pending.iter().any(|e| {
        matches!(
            e,
            Event::Settled(_, Outcome::Skipped(_) | Outcome::Unknown(_))
                | Event::Presented(_)
                | Event::Cancelled(_, _)
        )
    }) {
        // Queue and dispatch notifications have already been committed.
        return Ok(());
    }
    let tx = db.0.transaction()?;
    for &event in pending {
        match event {
            Event::Settled(a, Outcome::Skipped(reason) | Outcome::Unknown(reason)) => {
                let (from, to) = if matches!(event, Event::Settled(_, Outcome::Unknown(_))) {
                    // Correct an uncertain outcome later without reviving
                    // the provider loop it used to belong to.
                    tx.execute(
                        "UPDATE turn SET stopped=1 WHERE id=?",
                        [sql_id(a.batch.turn)?],
                    )?;
                    ("dispatched", "unknown")
                } else {
                    ("proposed", cancel_state(reason))
                };
                changed(tx.execute(
                    "UPDATE effect SET state=?,result=? WHERE id=? AND state=? AND owner=?",
                    params![
                        to,
                        format!("{reason:?}"),
                        sql_id(a.id)?,
                        from,
                        sql_id(a.activation)?
                    ],
                )?)?;
            }
            Event::Presented(c) | Event::Cancelled(c, _) => {
                let script = &scripts[&c.batch];
                if let Some((clip, p)) = progress
                    && *clip == c
                    && script.request != 0
                {
                    if let Some(id) = script.lines[c.index as usize].0 {
                        changed(tx.execute(
                            "UPDATE effect SET delivery=? WHERE id=? AND state='proposed'",
                            params![encode(p)?, id],
                        )?)?;
                    } else {
                        changed(tx.execute(
                            "UPDATE request SET delivery=? WHERE id=?",
                            params![encode(p)?, script.request],
                        )?)?;
                    }
                }
                if matches!(event, Event::Cancelled(..)) && script.request != 0 {
                    save_interrupted_line(&tx, script.request, script.lines[c.index as usize].0)?;
                }
                let Some(id) = script.lines[c.index as usize].0 else {
                    if script.request != 0 && matches!(event, Event::Presented(_)) {
                        let (reply,prior,line):(Id,String,String)=tx.query_row(
                                "SELECT m.id,m.body,q.body FROM request q JOIN turn t ON q.turn=t.id JOIN message m ON t.reply=m.id WHERE q.id=?",[script.request],
                                |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
                        tx.execute("UPDATE request SET shown=body WHERE id=?", [script.request])?;
                        changed(tx.execute(
                            "UPDATE message SET body=? WHERE id=?",
                            params![append(&prior, &line), reply],
                        )?)?;
                    }
                    continue;
                };
                let (state, reason) = match event {
                    Event::Cancelled(_, why) => (cancel_state(why), Some(format!("{why:?}"))),
                    _ => ("presented", None),
                };
                changed(tx.execute("UPDATE effect SET state=?,result=? WHERE id=? AND request=? AND state='proposed' AND owner IS NULL",
                        params![state,reason,id,script.request])?)?;
                if state == "presented" {
                    let (reply,prior,spoken):(Id,String,String)=tx.query_row(
                            "SELECT m.id,m.body,json_extract(e.arguments,'$.text') FROM effect e JOIN request q ON e.request=q.id
                            JOIN turn t ON q.turn=t.id JOIN message m ON t.reply=m.id WHERE e.id=?",[id],
                            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
                    changed(tx.execute(
                        "UPDATE message SET body=? WHERE id=?",
                        params![append(&prior, &spoken), reply],
                    )?)?;
                }
            }
            _ => {}
        }
    }
    tx.commit()?;
    Ok(())
}
fn cancel_state(why: Failure) -> &'static str {
    if matches!(why, Failure::Stop | Failure::Interrupted) {
        "cancelled"
    } else {
        "skipped"
    }
}

/// Inert evidence left by an interrupted turn. Owns no work queue,
/// worker, device, token or callback. Retrying cannot issue a command.
pub struct PendingStop {
    attempt: Attempt,
    stream: Stream,
    current: Option<Option<Id>>,
    progress: Progress,
    withdrawn: Option<Action>,
    events: Vec<Event>,
    scripts: HashMap<Batch, Script>,
    pending_delivery: Option<(Clip, Progress)>,
}
impl PendingStop {
    pub fn reply(&self) -> Id {
        self.attempt.reply
    }
    /// Display while the profile is unavailable. Never inspect beyond
    /// this particular speech step or reuse a historical replay's text.
    pub fn visible(&self, completed: &str) -> String {
        let fallback = || self.progress.displayed.clone();
        let fragment = if let Some((_, p)) = &self.pending_delivery {
            p.displayed.clone()
        } else if let Some(effect) = self.current {
            self.scripts
                .values()
                .find(|s| s.request == self.attempt.request)
                .and_then(|s| s.lines.iter().find(|(id, _)| *id == effect))
                .map_or_else(fallback, |(_, text)| text.clone())
        } else if self.scripts.is_empty() {
            let raw = self.stream.dialogue();
            if !raw.is_empty()
                && self.attempt.generation().opening(&raw) == crate::generation::Opening::Clear
            {
                raw
            } else {
                fallback()
            }
        } else {
            String::new()
        };
        append(completed, &fragment)
    }
    pub fn save(&mut self, db: &mut Store) -> Result<()> {
        let a = &self.attempt;
        if !self.events.is_empty() {
            // Deleting a branch also removes the rows these events update.
            // Keep strict row checks for every turn that still exists.
            if !db
                .0
                .prepare_cached("SELECT 1 FROM turn WHERE id=? AND reply=?")?
                .exists([a.turn, a.reply])?
            {
                return Ok(());
            }
            save_events(db, &self.events, &self.scripts, &self.pending_delivery)?;
            self.events.clear();
            self.scripts.clear();
        }
        if let Some(a) = self.withdrawn {
            db.withdraw_dispatch(a)?;
            self.withdrawn = None;
        }
        // A deadline or revocation may have journaled 'unknown' above.
        // That already stopped this turn, but a queue still needs recall.
        let stopped: Option<bool> =
            db.0.query_row(
                "SELECT stopped FROM turn WHERE id=? AND reply=?",
                [a.turn, a.reply],
                |row| row.get(0),
            )
            .optional()?;
        match stopped {
            None => Ok(()), // The owner deliberately deleted the branch.
            Some(true) => db.return_queue(a.turn),
            Some(false) => db
                .cut(a, &self.stream, self.current, self.progress.clone(), None)
                .map(|_| ()),
        }
    }
}
