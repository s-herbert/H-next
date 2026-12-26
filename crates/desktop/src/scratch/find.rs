//! One cancellable read snapshot per in-call search. Page through IDs
//! without holding the call owner or re-ranking the entire conversation.
use super::query::Query;
use super::*;

const SEARCHING: &str = "Searching this conversation…";
struct Work {
    read: Query<Vec<Id>>,
    movement: isize,
    first: isize,
}
#[derive(Default)]
pub(super) struct Finder {
    job: Option<Work>,
    hits: Vec<Id>,
    at: Option<usize>,
}
impl Finder {
    pub(super) fn pending(&self) -> bool {
        self.job.is_some()
    }
}

impl Scratch {
    pub(super) fn forget_find(&mut self) {
        if self.finder.pending() && self.active.status == SEARCHING {
            self.active.status.clear();
        }
        self.finder = Default::default();
    }

    pub(super) fn find(&mut self, direction: isize) -> Result<()> {
        if let Some(w) = &mut self.finder.job {
            w.movement = w.movement.saturating_add(direction);
            return Ok(());
        }
        if !self.finder.hits.is_empty() {
            return self.land_match(direction);
        }
        let (call, query) = (self.active.call, self.active.query.clone());
        if query.trim().is_empty() {
            self.active.status.clear();
            return Ok(());
        }
        let reader = self.db.run(|h| h.db.reader())?;
        self.finder.job = Some(Work {
            read: Query::start("find-call", move |flag| {
                reader.find_in_call(&query, call, flag)
            })?,
            first: direction,
            movement: 0,
        });
        self.active.status = SEARCHING.into();
        Ok(())
    }

    pub(super) fn poll_find(&mut self) -> Result<()> {
        let Some(job) = self.finder.job.as_ref() else {
            return Ok(());
        };
        let Some(result) = job.read.poll() else {
            return Ok(());
        };
        let first = job.first;
        let delta = job.movement;
        self.finder.job = None;
        self.finder.hits = result?;
        if self.finder.hits.is_empty() {
            self.active.status = "No matches".into();
            return Ok(());
        }
        self.finder.at = self
            .active
            .hit
            .and_then(|hit| self.finder.hits.iter().position(|id| *id == hit));
        let offset = if self.finder.at.is_some() {
            first
        } else if first < 0 {
            -1
        } else {
            0
        };
        self.land_match(delta.saturating_add(offset))
    }

    fn land_match(&mut self, delta: isize) -> Result<()> {
        let n = self.finder.hits.len();
        let pos = (self.finder.at.unwrap_or(0) as isize)
            .saturating_add(delta)
            .rem_euclid(n as isize) as usize;
        let target = self.finder.hits[pos];
        if self.running() || self.active.review.is_some() || self.active.setup {
            self.forget_find();
            return Ok(());
        }
        self.finder.at = Some(pos);
        self.active.hit = Some(target);
        self.active.status = format!("Match {} of {n}", pos + 1);
        if let Err(e) = self.land(target) {
            self.forget_find();
            self.clear_hit();
            return Err(e);
        }
        Ok(())
    }
}
