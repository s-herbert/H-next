//! A bounded version of H's Continue button. The repeat count is an
//! explicit instruction from the user, distinct from a provider follow-up.
//! It is always ephemeral. No automatic sends on recovery or relaunch.
use super::*;
use h_call::prompt::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Series {
    pub remaining: u16,
    pub redirect: bool,
}

impl Engine {
    fn message_for(&self, call: Id, redirect: bool) -> Result<DraftInput> {
        let plan = self.ensure_bound(call)?;
        let doc = self.db.inspect(plan.revision)?;
        let history = doc
            .blocks
            .iter()
            .find(|b| b.enabled && matches!(b.kind, Kind::History { .. }))
            .ok_or(Error::Invalid("The applied preset needs a history marker"))?;
        let (configured, default) = if redirect {
            (
                &history.options.steering_message,
                "Please take this in a new direction.",
            )
        } else {
            (&history.options.continue_message, "Please continue.")
        };
        let text = if configured.trim().is_empty() {
            default
        } else {
            configured.trim()
        };
        Ok(DraftInput {
            text: text.to_owned(),
            files: vec![],
        })
    }
    pub fn guidance(&mut self, call: Id, expected: Option<Id>, next: Option<Series>) -> Result<()> {
        let Some(series) = next else {
            self.snapshot.series = None;
            return Ok(());
        };
        if self.snapshot.active.map(|v| v.0) != expected
            || self.live.as_ref().is_some_and(|v| v.call != call)
            || self.snapshot.ticket.is_some()
            || self.snapshot.quest.is_some()
        {
            return Err(Error::Invalid("The turn or queue changed"));
        }
        if series.remaining == 0 {
            return Err(Error::Invalid("Choose at least one reply"));
        }
        if self.live.is_some() {
            if self
                .snapshot
                .series
                .is_some_and(|s| s.remaining != series.remaining)
            {
                return Err(Error::Invalid("Stop Continue before changing the count"));
            }
            self.snapshot.series = Some(series);
            Ok(())
        } else if !self.playback.idle() || self.playback.paused() {
            Err(Error::Invalid("Finish playback first"))
        } else {
            self.advance_series(call, series)
        }
    }
    pub fn recall_guidance(&mut self, call: Id, turn: Id) -> Result<DraftInput> {
        let Some(s) = self.snapshot.series.filter(|_| {
            self.snapshot.active.is_some_and(|v| v.0 == turn)
                && self.live.as_ref().is_some_and(|l| l.call == call)
        }) else {
            return Err(Error::Invalid("Continue already changed"));
        };
        let text = self.message_for(call, s.redirect)?;
        self.snapshot.series = None;
        Ok(text)
    }
    fn advance_series(&mut self, call: Id, series: Series) -> Result<()> {
        let text = self.message_for(call, series.redirect)?;
        self.accept(call, AcceptedInput::New(&text))?;
        self.snapshot.series = (series.remaining > 1).then_some(Series {
            remaining: series.remaining - 1,
            redirect: false,
        });
        Ok(())
    }
    pub(super) fn next_guidance(&mut self, call: Id, accepted: bool, attempt: &Attempt) {
        let Some(series) = self.snapshot.series.take() else {
            return;
        };
        if let Err(e) = self.try_advance(call, accepted, attempt, series) {
            self.snapshot.status = e.to_string()
        }
    }
    fn try_advance(
        &mut self,
        call: Id,
        accepted: bool,
        attempt: &Attempt,
        series: Series,
    ) -> Result<()> {
        if !accepted
            || !self.snapshot.status.is_empty()
            || self.snapshot.quest.is_some()
            || !self.after.is_empty()
            || self.stop_turn.load(Ordering::Acquire) == attempt.turn as u64
            || !self.db.delivered_reply(attempt)?
        {
            if self.snapshot.status.is_empty() {
                self.snapshot.status = "Continue stopped".into()
            }
            return Ok(());
        }
        self.db.select(call, attempt.reply)?;
        self.advance_series(call, series)
    }
}
