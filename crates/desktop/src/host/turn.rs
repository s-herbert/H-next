//! Keep a completed provider response until its journal transaction
//! succeeds. A retry does not ask the provider to generate it again.
use super::*;

pub(super) struct Received {
    pub response: Response,
    pub failed: Option<Progress>,
    mode: Mode,
    at: i64,
}

impl Engine {
    pub(super) fn receive_turn(&mut self, now: u64) -> Result<()> {
        if let Some(r) = &mut self.live
            && r.worker.is_some()
        {
            let before = r.stream.partial().len();
            let result = Self::receive(r);
            let replaying = self.playback.replaying().is_some();
            r.preview_pending |= before != r.stream.partial().len();
            if result.is_none()
                && !replaying
                && std::mem::take(&mut r.preview_pending)
                && !r.offer.ordered
                && r.attempt.generation().opening(r.stream.partial()) == Opening::Clear
            {
                self.playback.preview_text(&r.attempt, &r.stream)?;
            }
            if !replaying
                && !self.playback.paused()
                && !self.playback.provisional()
                && !self.playback.voice_enabled(r.attempt.turn)
            {
                r.clock.advance(r.dialogue.text(), now);
                self.snapshot.reveal(r.clock.shown(r.dialogue.text()));
                let ahead = self.display_ns.load(Ordering::Relaxed);
                self.snapshot.cue = r.clock.project(r.dialogue.text(), ahead);
                self.snapshot.projection = None;
                self.snapshot.upcoming = r
                    .clock
                    .next_onset(ahead)
                    .filter(|&ns| ns <= 30_000_000)
                    .and_then(|ns| Some((now + ns, r.clock.project(r.dialogue.text(), ns)?)));
            }
            if let Some(mut response) = result {
                r.worker.take();
                let ordered = r.offer.ordered;
                if ordered {
                    response.require_ordered();
                }
                let terminal = response.terminal();
                let mode = if ordered {
                    Mode::Ordered
                } else {
                    Mode::Deferred {
                        speech: self.playback.voice_enabled(r.attempt.turn),
                    }
                };
                let accepted = matches!(
                    (ordered, terminal),
                    (_, Terminal::Calls) | (false, Terminal::Complete)
                );
                self.output
                    .controls
                    .timing
                    .record(Timing::Terminal { accepted });
                let failed = if !accepted {
                    self.snapshot.status = match r.rejected {
                        Some(status) => format!("Provider rejected the request (HTTP {status})"),
                        None => format!("Reply ended  {terminal:?}"),
                    };
                    let progress = if self.playback.provisional() {
                        self.voice.interrupt(&self.output, &mut self.playback);
                        self.playback.progress().cloned().unwrap_or_default()
                    } else if !replaying {
                        Progress {
                            displayed: self.snapshot.caption.to_string(),
                            ..Default::default()
                        }
                    } else {
                        Progress::default()
                    };
                    self.playback.discard_preview();
                    Some(progress)
                } else {
                    r.attempt.remember(&mut response);
                    None
                };
                r.terminal = Some(Received {
                    response,
                    failed,
                    mode,
                    at: crate::timing::stamp(),
                });
            } else {
                let shown = if replaying {
                    ""
                } else {
                    &self.snapshot.caption
                };
                if (r.checkpoint_dirty || r.checkpoint_shown != shown.len())
                    && r.checkpoint.elapsed() >= Duration::from_millis(500)
                {
                    let saved = if self.playback.provisional()
                        && let Some(progress) = self.playback.progress()
                    {
                        self.db.checkpoint_progress(&r.attempt, &r.stream, progress)
                    } else {
                        self.db.checkpoint_visible(&r.attempt, &r.stream, shown)
                    };
                    r.checkpoint = Instant::now();
                    if saved.is_ok() {
                        r.checkpoint_dirty = false;
                        r.checkpoint_shown = shown.len();
                    } else {
                        r.checkpoint_dirty = true;
                        self.warn_checkpoint();
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn admit_terminal(&mut self, now: u64) -> Result<()> {
        let Some(r) = self.live.as_mut() else {
            return Ok(());
        };
        let Some(terminal) = &mut r.terminal else {
            return Ok(());
        };
        if let Some(progress) = &terminal.failed {
            self.db
                .finish_failure(&r.attempt, &terminal.response, progress)?;
        } else {
            r.batch = match self.playback.accept_live(
                &mut self.db,
                &r.attempt,
                &mut terminal.response,
                terminal.mode,
                now,
            ) {
                Err(Error::PermissionExpired) => {
                    self.playback.discard_preview();
                    self.snapshot.status = Error::PermissionExpired.to_string();
                    None
                }
                other => other?,
            };
            if let Some(batch) = r.batch {
                self.playback
                    .adopt(batch, std::mem::take(&mut r.clock), r.dialogue.text());
            } else if self.snapshot.status.is_empty() {
                self.snapshot.status = "Invalid response".into();
            }
        }
        let at = terminal.at;
        r.terminal = None;
        if self.db.activity(r.attempt.request, at).is_err() {
            self.snapshot.notice = Some("Reply saved without the latest activity time.");
        }
        Ok(())
    }

    /// Do not drop the active attempt until the continuation or queued
    /// admission has a durable owner. No provider call happens on a retry.
    pub(super) fn advance_turn(&mut self) -> Result<()> {
        let old = self.live.as_ref().unwrap();
        let next = if old.batch.is_none() {
            None
        } else {
            #[cfg(feature = "media")]
            {
                let authorized = old.frame.is_some()
                    && self.ensure_bound(old.call)?.route == *old.attempt.route();
                let old = self.live.as_mut().unwrap();
                let frame = if authorized { old.frame.as_mut() } else { None };
                self.player
                    .continue_with(&mut self.db, &old.attempt, frame)?
            }
            #[cfg(not(feature = "media"))]
            self.db.follow_up(&old.attempt)?
        };
        if next.is_none() && self.snapshot.ticket.is_some() {
            self.start_replays()?;
            let old = self.live.as_ref().unwrap();
            self.db.select(old.call, old.attempt.reply)?;
        }
        let old = self.live.take().unwrap();
        self.snapshot.active = None;
        if let Some(next) = next {
            self.again(old.call, next, old.offer, old.access)?;
        } else if let Some(token) = self.snapshot.ticket.take() {
            let draft = self
                .queue
                .take(old.attempt.turn, token)
                .ok_or(Error::Invalid("missing queued input"))?;
            let result = if self.snapshot.quest.is_some() {
                Err(Error::Invalid("Queued input returned to parent draft"))
            } else {
                self.accept(old.call, AcceptedInput::Queued(old.attempt.turn, &draft))
            };
            if let Err(error) = result {
                self.returned = Some(draft);
                self.snapshot.returned = true;
                self.snapshot.status = error.to_string();
                self.journal.recall = Some(old.attempt.turn);
                self.save_retired()?;
            }
        } else {
            self.next_guidance(old.call, old.batch.is_some(), &old.attempt);
        }
        Ok(())
    }
}
