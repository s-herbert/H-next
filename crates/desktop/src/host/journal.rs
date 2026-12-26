//! Retain observations and rejected writes, never a command to run again.
//! The serialized call has one live turn and at most one action in flight.
//! While a required write is outstanding, no new turn can be admitted.
use super::*;
use h_call::lane::Action;
use std::collections::VecDeque;

pub(super) struct Receipt {
    pub action: Action,
    pub at: u64,
    pub ok: bool,
    pub message: String,
    #[cfg(feature = "media")]
    pub frame: Option<crate::player::Snapshot>,
}
#[derive(Default)]
pub(super) struct Journal {
    pub stopped: Option<Box<PendingStop>>,
    pub recall: Option<Id>,
    pub receipts: VecDeque<Receipt>,
    summary: Option<PendingSummary>,
    pub retry_at: u64,
    failure: Option<SaveFailure>,
    #[cfg(feature = "media")]
    playlist_failure: Option<SaveFailure>,
}
struct SaveFailure {
    since: u64,
    message: Arc<str>,
}
impl SaveFailure {
    fn record(slot: &mut Option<Self>, now: u64, error: &Error) {
        // Only a successful save resets the clock. An attempted retry or
        // a different error from the next write is still the same outage.
        let since = slot.as_ref().map_or(now, |failure| failure.since);
        *slot = Some(Self {
            since,
            message: format!(
                "Save failed ({error}). Still retrying. Copy unsaved text, then restart H-next. Unsaved changes may be lost."
            ).into(),
        });
    }
    fn warning(&self, now: u64) -> Option<Arc<str>> {
        (now.saturating_sub(self.since) >= 10 * SECOND).then(|| self.message.clone())
    }
}
const WAITING: &str = "Waiting for storage. Unsaved changes will retry automatically.";
const SAVED: &str = "Changes saved.";
impl Engine {
    pub(super) fn retry(&mut self, now: u64, error: &Error) {
        self.journal.retry_at = now.saturating_add(SECOND / 4);
        SaveFailure::record(&mut self.journal.failure, now, error);
        self.snapshot.notice = Some(WAITING);
    }
    #[cfg(feature = "media")]
    pub(super) fn playlist_failed(&mut self, now: u64, error: &Error) {
        SaveFailure::record(&mut self.journal.playlist_failure, now, error);
    }
    pub(super) fn ready_to_write(&mut self, now: u64) -> bool {
        if self.journal.retry_at > now {
            return false;
        }
        self.journal.retry_at = 0;
        true
    }
    pub(super) fn sync_storage(&mut self, now: u64) {
        // A retry becoming due is not evidence the transaction committed.
        // Publish recovery only after the pending writes have drained.
        self.snapshot.saving = self.saving();
        if !self.snapshot.saving {
            self.journal.failure = None;
            if self.snapshot.notice == Some(WAITING) {
                self.snapshot.notice = Some(SAVED);
            }
        }
        self.snapshot.save_error = self.journal.failure.as_ref().and_then(|f| f.warning(now));
        #[cfg(feature = "media")]
        if self.player.save_pending() {
            self.snapshot.saving = true;
            if self.snapshot.save_error.is_none() {
                self.snapshot.save_error = self
                    .journal
                    .playlist_failure
                    .as_ref()
                    .and_then(|f| f.warning(now));
            }
        } else {
            self.journal.playlist_failure = None;
        }
    }
    pub(super) fn warn_checkpoint(&mut self) {
        if self.journal.retry_at == 0 {
            self.snapshot.notice =
                Some("Could not save the latest playback checkpoint. Playback is continuing.");
        }
    }
    pub(super) fn saving(&self) -> bool {
        self.journal.stopped.is_some()
            || self.journal.recall.is_some()
            || !self.journal.receipts.is_empty()
            || self.journal.summary.is_some()
            || self.journal.retry_at != 0
    }
    pub fn finish_summary(&mut self, receipt: PendingSummary) -> Result<()> {
        // A second generation is blocked until this receipt commits.
        // Leave the draft in the editor, even during a prolonged outage.
        if self.journal.summary.is_some() {
            return Err(Error::Invalid("Waiting for the last summary to save"));
        }
        match self.db.save_summary_receipt(&receipt) {
            Err(error @ (Error::Database(_) | Error::Io(_))) => {
                self.journal.summary = Some(receipt);
                self.retry(self.now(), &error);
                self.sync();
                Ok(())
            }
            other => other,
        }
    }
    pub(super) fn check_send(&self) -> Result<()> {
        if self.saving() {
            return Err(Error::Invalid("Waiting for the last turn to save"));
        }
        #[cfg(feature = "media")]
        if self.player.save_pending() {
            return Err(Error::Invalid("Waiting for the playlist to save"));
        }
        Ok(())
    }
    // After Stop the visible reply can be newer than its SQLite row.
    // Opening an editor or delete prompt on the old text would allow a
    // later save to overwrite the recovered reply.
    pub fn check_reply_saved(&self, id: Id) -> Result<()> {
        if self
            .journal
            .stopped
            .as_ref()
            .is_some_and(|stop| stop.reply() == id)
        {
            return Err(Error::Invalid("Wait for this reply to save"));
        }
        Ok(())
    }
    /// The original queued text must be returned in storage *before*
    /// a composer containing its restored copy overwrites the saved draft.
    pub fn save_composer(&mut self, call: Id, draft: &str) -> Result<()> {
        self.save_retired()?;
        self.db.save_composer(call, draft)
    }
    pub(super) fn save_retired(&mut self) -> Result<()> {
        if let Some(stop) = &mut self.journal.stopped {
            stop.save(&mut self.db)?;
            self.journal.stopped = None;
            self.snapshot.unsaved_reply = None;
        }
        if let Some(turn) = self.journal.recall {
            self.db.return_queue(turn)?;
            self.journal.recall = None;
        }
        if let Some(receipt) = &self.journal.summary {
            self.db.save_summary_receipt(receipt)?;
            self.journal.summary = None;
        }
        Ok(())
    }
    pub(super) fn record_result(&mut self, receipt: Receipt) {
        self.snapshot.reported(receipt.action, receipt.ok);
        self.output
            .controls
            .timing
            .action(receipt.action, Some(receipt.ok));
        self.journal.receipts.push_back(receipt);
    }
    pub(super) fn save_results(&mut self) -> Result<()> {
        while let Some(r) = self.journal.receipts.front() {
            let _current = self
                .playback
                .observe(&mut self.db, r.at, r.action, r.ok, &r.message)?;
            let _saved = self.journal.receipts.pop_front().unwrap();
            #[cfg(feature = "media")]
            if _current
                && let Some(frame) = _saved.frame
                && let Some(live) = &mut self.live
                && live.batch == Some(_saved.action.batch)
            {
                live.frame = Some(frame)
            }
        }
        Ok(())
    }
    pub(super) fn disposition(&mut self, problem: Error) {
        if matches!(problem, Error::Database(_) | Error::Io(_)) {
            self.retry(self.now(), &problem);
        } else {
            // An invalid request is not a storage retry. Retire only its
            // owner, without clearing a separate replay, plugin or player.
            if let Some(draft) = self.stop_active() {
                self.returned = Some(draft);
                self.snapshot.returned = true;
            }
            self.snapshot.status = problem.to_string();
        }
    }
}

#[cfg(test)]
#[test]
fn retries_keep_the_first_failure_time_and_report_the_latest_cause() -> Result<()> {
    let mut e = Engine::new(None)?;
    let first = Error::Io(std::io::Error::other("file busy"));
    let latest = Error::Io(std::io::Error::other("disk full"));
    for i in 0..40 {
        let now = i * SECOND / 4;
        assert!(e.ready_to_write(now));
        e.retry(now, &first);
        e.sync_storage(now);
        assert!(
            e.snapshot
                .storage_status()
                .unwrap()
                .starts_with("Waiting for storage")
        );
        assert!(!e.ready_to_write(now + 1));
    }
    assert!(e.ready_to_write(10 * SECOND));
    e.retry(10 * SECOND, &latest);
    e.snapshot.notice = Some("Other notice");
    e.sync_storage(10 * SECOND);
    let alert = e.snapshot.storage_status().unwrap();
    assert!(alert.contains("disk full") && alert.contains("restart H-next"));
    assert!(!alert.contains("file busy"));
    assert!(e.ready_to_write(11 * SECOND));
    e.sync_storage(11 * SECOND);
    assert!(e.snapshot.storage_status().is_none());
    assert_eq!(e.snapshot.notice, Some("Other notice"));
    e.retry(12 * SECOND, &first);
    e.sync_storage(12 * SECOND);
    assert!(e.snapshot.save_error.is_none());
    Ok(())
}

#[cfg(all(test, windows, feature = "media"))]
#[test]
fn a_playlist_problem_keeps_its_own_deadline_across_a_short_turn_failure() -> Result<()> {
    let mut e = Engine::new(None)?;
    let call = e.db.new_call("test")?;
    e.scope(call)?;
    e.player
        .change(call, 1, crate::player::Command::Volume(750), &e.output, 0)?;
    let lock = crate::block_writes(&e._dir.as_ref().unwrap().path().join("scratch.sqlite"))?;
    e.tick_player(0);
    e.sync_storage(0);
    assert!(e.snapshot.saving && e.check_send().is_err());
    e.retry(
        9 * SECOND,
        &Error::Io(std::io::Error::other("temporary turn fault")),
    );
    e.sync_storage(9 * SECOND);
    assert!(e.snapshot.save_error.is_none());
    assert!(e.ready_to_write(10 * SECOND));
    e.tick_player(10 * SECOND);
    e.sync_storage(10 * SECOND);
    let status = e.snapshot.storage_status().unwrap();
    assert!(status.contains("restart H-next") && !status.contains("temporary turn fault"));
    assert!(e.check_send().is_err());
    drop(lock);
    e.tick_player(11 * SECOND);
    e.sync_storage(11 * SECOND);
    assert!(e.snapshot.storage_status().is_none());
    e.check_send()?;
    assert_eq!(e.db.playlist(call, 1)?.level, 750);
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn an_executed_effect_is_not_repeated_when_its_receipt_fails_or_stop_follows() -> Result<()> {
    use h_call::{
        prompt::{Block, Kind, Preset, Route, Transport},
        voice_fx::Preset as Fx,
    };
    use serde_json::json;
    for control in ["resume", "stop", "steer", "unissued"] {
        let stop = control == "stop";
        let steer = control == "steer";
        let mut e = Engine::new(None)?;
        let path = e._dir.as_ref().unwrap().path().join("scratch.sqlite");
        let call = e.db.new_call("fixture")?;
        let key = e.db.new_preset("fixture")?;
        let mut p = Preset::default();
        p.blocks.push(Block::new(
            1,
            "history",
            Kind::History {
                welcome: String::new(),
            },
        ));
        p.tools.entry("core/voice_fx".into()).or_default().enabled = true;
        let revision = e.db.revise(key, &p)?;
        e.db.bind(
            call,
            &Plan {
                revision,
                speaker: "test".into(),
                display: "test".into(),
                route: Route {
                    transport: Transport::Auto,
                    websocket: false,
                    provider: "script".into(),
                    model: "A".into(),
                    protocol: "chat".into(),
                    endpoint: "http://127.0.0.1".parse().unwrap(),
                },
            },
        )?;
        e.scope(call)?;
        e.start(
            call,
            Source::Selected,
            &DraftInput {
                text: "begin".into(),
                files: vec![],
            },
        )?;
        // Substitute the finished script before the first controller tick.
        let r = e.live.as_mut().unwrap();
        r.worker = None;
        let reply = r.attempt.reply;
        let body = json!({"model":"A","choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[
            {"id":"a","function":{"name":"voice_fx","arguments":"{\"preset\":\"ethereal\"}"}},
            {"id":"b","function":{"name":"speak","arguments":"{\"text\":\"After the effect.\"}"}}
        ]}}]});
        let response = Stream::complete(body.to_string().as_bytes(), |name, args| {
            r.offer.accepts(name, args)
        });
        r.batch = e
            .playback
            .accept_live(&mut e.db, &r.attempt, response, Mode::Ordered, 0)?;
        let command = e.playback.dispatch_command(&mut e.db, 0)?.unwrap();
        let action = command.action;
        if control == "unissued" {
            e.stop_turn.store(action.batch.turn, Ordering::Release);
            let lock = crate::block_writes(&path)?;
            assert!(e.execute(command, 0)?.is_none());
            e.tick();
            assert!(!e.snapshot.busy() && e.snapshot.saving);
            assert_eq!(e.output.controls.effect(), Fx::Off);
            drop(lock);
            e.journal.retry_at = 0;
            e.tick();
            assert!(!e.snapshot.saving);
            let effects = e.db.effects(reply)?;
            assert_eq!(effects.len(), 2);
            assert!(effects.iter().all(|f| f.state == "cancelled"));
            assert!(e.db.message(reply)?.text.is_empty());
            continue;
        }
        let message = e.execute(command, 0)?.unwrap();
        assert_eq!(e.output.controls.effect(), Fx::Ethereal);
        if steer {
            e.enter(
                call,
                Source::Selected,
                e.snapshot.active,
                None,
                DraftInput {
                    text: "wait".into(),
                    files: vec![],
                },
            )?;
        }
        let lock = crate::block_writes(&path)?;
        e.record_result(Receipt {
            action,
            at: 0,
            ok: true,
            message,
            #[cfg(feature = "media")]
            frame: None,
        });
        e.tick();
        assert!(e.snapshot.saving && e.snapshot.caption.is_empty());
        assert_eq!(e.journal.receipts.len(), 1);
        // A user change after dispatch must survive the storage retry.
        e.effect(Fx::Dreamy);
        if stop {
            e.stop(e.snapshot.active)?;
            assert!(!e.snapshot.busy());
        }
        drop(lock);
        if steer {
            e.enter(
                call,
                Source::Selected,
                e.snapshot.active,
                e.snapshot.ticket,
                DraftInput::default(),
            )?;
            let a = &e.live.as_ref().unwrap().attempt;
            let history = json!(a.chat_messages(a.route())?).to_string();
            assert!(history.contains("confirmed") && !history.contains("unknown"));
        }
        e.journal.retry_at = 0;
        e.tick();
        assert!(!e.snapshot.saving);
        assert_eq!(e.output.controls.effect(), Fx::Dreamy);
        let fx = e.db.effects(reply)?;
        assert_eq!(fx[0].state, "confirmed");
        assert_eq!(
            fx[1].state,
            if stop || steer {
                "cancelled"
            } else {
                "proposed"
            }
        );
        assert_eq!(e.live.is_none(), stop);
        if !stop && !steer {
            assert!(e.playback.current().is_some());
        }
    }
    Ok(())
}
