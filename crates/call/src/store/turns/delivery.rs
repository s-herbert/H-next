//! One host controller for a live lane. Flush terminal reports before the next
//! dispatch. No database operations are performed by the audio callback.
use super::*;
use crate::{
    chat::Terminal,
    lane::{Batch, Clip, Event, Lane},
    speech::sanitize,
};
use std::collections::HashMap;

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
        r: Response,
        mode: Mode,
        deadline: u64,
    ) -> Result<Option<Batch>> {
        self.flush(db)?;
        let mut lines = vec![];
        let reserve = match mode {
            Mode::Deferred { .. } => {
                let spoken = sanitize(r.text());
                let terminal = r.terminal();
                let has_calls = !r.calls().is_empty();
                let defer =
                    !spoken.is_empty() && matches!(terminal, Terminal::Calls | Terminal::Complete);
                let intents = db.finish_response(a, r, defer.then_some(&spoken), None)?;
                if !matches!(terminal, Terminal::Calls | Terminal::Complete)
                    || (has_calls && intents.is_empty())
                {
                    return Ok(None);
                }
                if !spoken.is_empty() {
                    lines.push((None, spoken));
                }
                if lines.is_empty() && intents.is_empty() {
                    return Ok(None);
                }
                self.lane
                    .enqueue(a.turn as u64, lines.len() as u16, &intents, deadline)
            }
            Mode::Ordered => {
                if r.terminal() != Terminal::Calls {
                    let mut r = r;
                    r.require_ordered();
                    db.finish(a, r)?;
                    return Ok(None);
                }
                let tx = db.0.transaction()?;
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
                Received::from_response(&r, !valid).record(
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
                for c in r.calls {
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
                tx.commit()?;
                self.lane.ordered(a.turn as u64, &steps, deadline)
            }
        };
        let Ok(batch) = reserve else {
            db.0.execute("UPDATE effect SET state='skipped',result='lane rejected' WHERE request=? AND state='proposed'",[a.request])?;
            if matches!(reserve, Err(crate::lane::Rejected::InvalidOwner)) {
                return Err(Error::PermissionExpired);
            }
            return Err(Error::Invalid("delivery reservation rejected"));
        };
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
    pub(crate) fn suppress_after(&mut self, db: &mut Store, c: Clip, why: Failure) -> Result<()> {
        if !self.lane.suppress_after(c, why) {
            return Err(Error::Invalid("no active speech"));
        }
        self.flush(db)
    }
    pub fn omit(&mut self, db: &mut Store, c: Clip, why: Failure) -> Result<bool> {
        let accepted = self.lane.omit(c, why);
        self.flush(db)?;
        Ok(accepted)
    }
    pub fn pause(&mut self, db: &mut Store, paused: bool, now: u64) -> Result<()> {
        self.lane.pause(paused, now);
        self.flush(db)
    }
    /// Stop a generating turn as well as queued playback in this session.
    pub fn interrupt(&mut self, db: &mut Store, a: &Attempt, stream: &Stream) -> Result<()> {
        self.cut(db, a, stream, Progress::default(), None)
            .map(|_| ())
    }
    pub fn cut(
        &mut self,
        db: &mut Store,
        a: &Attempt,
        stream: &Stream,
        progress: Progress,
        steer: Option<&DraftInput>,
    ) -> Result<Option<Attempt>> {
        self.flush(db)?;
        let current = self.lane.current().and_then(|c| {
            let s = self.scripts.get(&c.batch)?;
            (s.request == a.request).then(|| s.lines[c.index as usize].0)
        });
        let next = db.cut(a, stream, current, progress, steer)?;
        self.lane.cancel_turn(a.turn as u64, Failure::Interrupted);
        // Already journaled in the same transaction as the steer/stop.
        for event in self.lane.events() {
            if let Event::Drained(key) = event {
                self.scripts.remove(&key);
            }
        }
        next.map(|id| db.continued(a, id)).transpose()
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
        self.tick(db, now)?;
        let action = self.lane.dispatch(now, |a| db.dispatch(a))?;
        self.flush(db)?;
        Ok(action)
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
        let tx = db.0.transaction()?;
        for &event in self.lane.pending() {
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
                    let script = &self.scripts[&c.batch];
                    if matches!(event, Event::Cancelled(..)) && script.request != 0 {
                        save_interrupted_line(
                            &tx,
                            script.request,
                            script.lines[c.index as usize].0,
                        )?;
                    }
                    if matches!(event, Event::Presented(_))
                        && let Some((clip, p)) = &self.progress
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
                    let Some(id) = script.lines[c.index as usize].0 else {
                        if script.request != 0 && matches!(event, Event::Presented(_)) {
                            let (reply,prior,line):(Id,String,String)=tx.query_row(
                                "SELECT m.id,m.body,q.body FROM request q JOIN turn t ON q.turn=t.id JOIN message m ON t.reply=m.id WHERE q.id=?",[script.request],
                                |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
                            tx.execute(
                                "UPDATE request SET shown=body WHERE id=?",
                                [script.request],
                            )?;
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
        for e in self.lane.events() {
            if let Event::Presented(c) = e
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
fn cancel_state(why: Failure) -> &'static str {
    if matches!(why, Failure::Stop | Failure::Interrupted) {
        "cancelled"
    } else {
        "skipped"
    }
}
