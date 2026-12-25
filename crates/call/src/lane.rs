//! One serialized owner. Times are monotonic nanoseconds in the host clock.
//! The worker may finish decoding long before the final sample is presented.
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Batch {
    pub session: u64,
    pub turn: u64,
    pub sequence: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub batch: Batch,
    pub index: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub batch: Batch,
    pub id: u64,
    pub activation: u64,
    pub scene: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    Stop,
    Speech,
    Omitted,
    OwnerGone,
    Permission,
    SceneChanged,
    Deadline,
    RouteLost,
    Interrupted,
    Dependency,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Confirmed,
    Failed,
    Skipped(Failure),
    Unknown(Failure),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Queued(Batch),
    Submitted(Clip, u64),
    Presented(Clip),
    Cancelled(Clip, Failure),
    Eligible(Action),
    Dispatched(Action),
    Settled(Action, Outcome),
    Drained(Batch),
}

#[derive(Clone, Copy)]
enum Step {
    Speech(Clip),
    Effect(Action),
}

struct Entry {
    key: Batch,
    steps: VecDeque<Step>,
    ordered: bool,
    deadline: u64,
    progress_window: Option<u64>,
}

/// A validated slot with no visible events yet. Dropping it rolls back
/// admission without altering the queue or consuming an identity.
pub(crate) struct Reservation<'a> {
    lane: &'a mut Lane,
    entry: Entry,
}
impl Reservation<'_> {
    pub(crate) fn commit(self) -> Batch {
        let key = self.entry.key;
        self.lane.sequence += 1;
        self.lane.entries.push_back(self.entry);
        self.lane.events.push(Event::Queued(key));
        self.lane.advance(self.lane.now);
        key
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejected {
    Capacity,
    Duplicate,
    Expired,
    InvalidOwner,
}

/// The caller supplies a fresh session identity on restart. Never reconstruct
/// pending work from history. Only the controller thread mutates this lane.
pub struct Lane {
    session: u64,
    sequence: u64,
    now: u64,
    paused: bool,
    entries: VecDeque<Entry>,
    end: Option<u64>,
    inflight: Option<Action>,
    external_deadline: u64,
    owners: HashSet<u64>,
    scene: u64,
    events: Vec<Event>,
}

/// Replays and live replies share this bound.
pub const MAX_BATCHES: usize = 64;

impl Lane {
    pub fn new(session: u64) -> Self {
        Self {
            session,
            sequence: 0,
            now: 0,
            paused: false,
            entries: VecDeque::new(),
            end: None,
            inflight: None,
            external_deadline: 0,
            owners: HashSet::new(),
            scene: 0,
            events: vec![],
        }
    }
    pub(crate) fn pending(&self) -> &[Event] {
        &self.events
    }
    pub fn events(&mut self) -> impl Iterator<Item = Event> + '_ {
        self.events.drain(..)
    }
    pub fn activate(&mut self, activation: u64) {
        self.owners.insert(activation);
    }
    pub fn revoke(&mut self, activation: u64) {
        self.owners.remove(&activation);
        self.invalidate(|a| a.activation == activation, Failure::OwnerGone);
    }
    /// Revoke specific model actions without shutting down their owner
    /// or cancelling unrelated commands that happen to use that owner.
    pub(crate) fn withdraw(&mut self, actions: &[u64]) {
        self.invalidate(|a| actions.contains(&a.id), Failure::Permission);
    }
    pub fn seek(&mut self, generation: u64) {
        self.scene = generation;
        self.invalidate(
            |a| a.scene.is_some_and(|s| s != generation),
            Failure::SceneChanged,
        );
    }
    fn invalidate(&mut self, matches: impl Fn(&Action) -> bool, reason: Failure) {
        if self.inflight.as_ref().is_some_and(&matches) {
            let a = self.inflight.take().unwrap();
            self.events
                .push(Event::Settled(a, Outcome::Unknown(reason)));
            self.discard_tail(reason);
        }
        for entry in &mut self.entries {
            let mut cut = false;
            entry.steps.retain(|step| {
                if cut || matches!(step, Step::Effect(a) if matches(a)) {
                    cut = entry.ordered;
                    self.events.push(step.cancel(reason));
                    false
                } else {
                    true
                }
            });
        }
        self.advance(self.now);
    }

    /// H-style delivery. Every action depends on all associated speech.
    pub fn enqueue(
        &mut self,
        turn: u64,
        count: u16,
        actions: &[Intent],
        deadline: u64,
    ) -> Result<Batch, Rejected> {
        Ok(self.deferred(turn, count, actions, deadline)?.commit())
    }
    pub(crate) fn deferred(
        &mut self,
        turn: u64,
        count: u16,
        actions: &[Intent],
        deadline: u64,
    ) -> Result<Reservation<'_>, Rejected> {
        if count > 256 || actions.len() > 64 {
            return Err(Rejected::Capacity);
        }
        self.reserve(
            turn,
            std::iter::repeat_n(None, count as usize).chain(actions.iter().copied().map(Some)),
            false,
            deadline,
        )
    }

    /// One indivisible reservation. Each speech step (None) or action requires
    /// success of its predecessors, independent of later turns in the lane.
    pub(crate) fn ordered(
        &mut self,
        turn: u64,
        steps: &[Option<Intent>],
        deadline: u64,
    ) -> Result<Reservation<'_>, Rejected> {
        if steps.is_empty() || steps.len() > 64 {
            return Err(Rejected::Capacity);
        }
        self.reserve(turn, steps.iter().copied(), true, deadline)
    }

    fn reserve(
        &mut self,
        turn: u64,
        items: impl Iterator<Item = Option<Intent>>,
        ordered: bool,
        deadline: u64,
    ) -> Result<Reservation<'_>, Rejected> {
        if self.entries.len() >= MAX_BATCHES {
            return Err(Rejected::Capacity);
        }
        if deadline <= self.now {
            return Err(Rejected::Expired);
        }
        let key = Batch {
            session: self.session,
            turn,
            sequence: self.sequence,
        };
        let mut ids = HashSet::new();
        let mut steps = VecDeque::new();
        let mut index = 0;
        for item in items {
            if let Some(Intent {
                id,
                activation,
                scene,
            }) = item
            {
                if !ids.insert(id) {
                    return Err(Rejected::Duplicate);
                }
                if !self.owners.contains(&activation) || scene.is_some_and(|s| s != self.scene) {
                    return Err(Rejected::InvalidOwner);
                }
                steps.push_back(Step::Effect(Action {
                    batch: key,
                    id,
                    activation,
                    scene,
                }));
            } else {
                steps.push_back(Step::Speech(Clip { batch: key, index }));
                index += 1;
            }
        }
        Ok(Reservation {
            lane: self,
            entry: Entry {
                key,
                steps,
                ordered,
                deadline,
                progress_window: None,
            },
        })
    }

    /// An ordinary reservation has a fixed deadline. A live call can instead
    /// expire on lack of progress, including time behind historical speech.
    pub(crate) fn watch_progress(&mut self, batch: Batch, window: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.key == batch) {
            entry.progress_window = Some(window);
        }
    }
    pub(crate) fn progressed(&mut self, clip: Clip) {
        // No refresh from a late sample, a paused controller, a caption
        // preview or a worker filling the audio queue. A tool in flight
        // retains its original external deadline.
        if self.paused || self.current() != Some(clip) {
            return;
        }
        for entry in &mut self.entries {
            if let Some(window) = entry.progress_window {
                entry.deadline = entry.deadline.max(self.now.saturating_add(window));
            }
        }
    }

    pub fn current(&self) -> Option<Clip> {
        match self.entries.front()?.steps.front()? {
            Step::Speech(c) if self.inflight.is_none() => Some(*c),
            _ => None,
        }
    }
    /// Only adjacent speech in a single validated reservation can be
    /// prepared early. An action, even a local one, may change the plan.
    pub(crate) fn following_speech(&self, current: Clip) -> Option<Clip> {
        if self.paused || self.current() != Some(current) {
            return None;
        }
        match self.entries.front()?.steps.get(1)? {
            Step::Speech(next) => Some(*next),
            Step::Effect(_) => None,
        }
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn idle(&self) -> bool {
        self.entries.is_empty()
    }

    /// Hold the release gate, including a final device block already in flight.
    /// Already dispatched work keeps its own wall-clock timeout.
    pub fn pause(&mut self, paused: bool, now: u64) {
        self.advance(now);
        self.paused = paused;
    }

    /// End includes the device prediction and the caller's uncertainty budget.
    pub fn submitted(&mut self, clip: Clip, end: u64) -> bool {
        if self.paused || self.current() != Some(clip) || self.end.is_some() {
            return false;
        }
        self.events.push(Event::Submitted(clip, end));
        self.end = Some(end);
        self.advance(self.now);
        true
    }
    pub fn omit(&mut self, clip: Clip, why: Failure) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.key == clip.batch) else {
            return false;
        };
        let Some(i) = self.entries[pos]
            .steps
            .iter()
            .position(|s| matches!(s,Step::Speech(c) if *c==clip))
        else {
            return false;
        };
        let head = self.inflight.is_none() && i == 0 && pos == 0;
        let entry = &mut self.entries[pos];
        if head {
            self.end = None;
        }
        if entry.ordered {
            self.events
                .extend(entry.steps.drain(i..).map(|step| step.cancel(why)));
        } else {
            entry.steps.remove(i);
            self.events.push(Event::Cancelled(clip, why));
            entry.steps.retain(|s| {
                if matches!(s, Step::Effect(_)) {
                    self.events.push(s.cancel(why));
                    false
                } else {
                    true
                }
            });
        }
        if entry.steps.is_empty() && (pos != 0 || self.inflight.is_none()) {
            self.cancel(pos, why);
        }
        self.advance(self.now);
        true
    }

    fn discard_tail(&mut self, reason: Failure) {
        if let Some(e) = self.entries.front_mut()
            && e.ordered
        {
            self.events
                .extend(e.steps.drain(..).map(|s| s.cancel(reason)));
        }
    }

    pub fn stop(&mut self, why: Failure) {
        self.paused = false;
        while !self.entries.is_empty() {
            self.cancel(0, why)
        }
    }
    /// Remove executable steps immediately, even when the journal is
    /// unavailable. Earlier, uncommitted observations still belong to
    /// this turn. Unrelated historical speech remains exactly in place.
    pub(crate) fn detach_turn(&mut self, turn: u64) -> Vec<Event> {
        let events = self
            .events
            .extract_if(.., |event| {
                let batch = match event {
                    Event::Queued(b) | Event::Drained(b) => *b,
                    Event::Submitted(c, _) | Event::Presented(c) | Event::Cancelled(c, _) => {
                        c.batch
                    }
                    Event::Eligible(a) | Event::Dispatched(a) | Event::Settled(a, _) => a.batch,
                };
                batch.turn == turn
            })
            .collect();
        let keep = self.events.len();
        self.cancel_turn(turn, Failure::Interrupted);
        // Stop settles the removed work in one database transaction.
        self.events.truncate(keep);
        events
    }
    pub(crate) fn cancel_turn(&mut self, turn: u64, why: Failure) {
        for i in (0..self.entries.len()).rev() {
            if self.entries[i].key.turn == turn {
                self.cancel(i, why);
            }
        }
    }
    fn cancel(&mut self, i: usize, why: Failure) {
        let entry = self.entries.remove(i).unwrap();
        if i == 0 {
            self.end = None;
            if let Some(a) = self.inflight.take() {
                self.events.push(Event::Settled(a, Outcome::Unknown(why)));
            }
        }
        self.events
            .extend(entry.steps.into_iter().map(|s| s.cancel(why)));
        self.events.push(Event::Drained(entry.key));
    }

    pub fn advance(&mut self, now: u64) {
        let delta = now.saturating_sub(self.now);
        self.now = self.now.max(now);
        if self.paused && delta > 0 {
            for entry in &mut self.entries {
                entry.deadline = entry.deadline.saturating_add(delta);
            }
            self.end = self.end.map(|end| end.saturating_add(delta));
        }
        if self.inflight.is_some() && self.now >= self.external_deadline {
            self.cancel(0, Failure::Deadline);
        }
        for i in (0..self.entries.len()).rev() {
            if self.entries[i].deadline <= self.now {
                self.cancel(i, Failure::Deadline);
            }
        }
        while let Some(e) = self.entries.front_mut() {
            if !self.paused && self.end.is_some_and(|end| end <= self.now) {
                self.end = None;
                let Some(Step::Speech(c)) = e.steps.pop_front() else {
                    unreachable!()
                };
                self.events.push(Event::Presented(c));
            }
            if !e.steps.is_empty() || self.inflight.is_some() {
                break;
            }
            self.events.push(Event::Drained(e.key));
            self.entries.pop_front();
        }
    }

    /// Journal the dispatch before giving the worker a command. A failed write
    /// leaves the head in place, so nothing external can have run.
    pub fn dispatch<E>(
        &mut self,
        now: u64,
        record: impl FnOnce(Action) -> Result<(), E>,
    ) -> Result<Option<Action>, E> {
        self.advance(now);
        if self.paused || self.inflight.is_some() {
            return Ok(None);
        }
        let Some(entry) = self.entries.front_mut() else {
            return Ok(None);
        };
        let Some(&Step::Effect(action)) = entry.steps.front() else {
            return Ok(None);
        };
        self.events.push(Event::Eligible(action));
        record(action)?;
        entry.steps.pop_front();
        self.external_deadline = entry.deadline;
        self.inflight = Some(action);
        self.events.push(Event::Dispatched(action));
        Ok(Some(action))
    }
    pub(crate) fn awaiting(&self, action: Action) -> bool {
        self.inflight == Some(action)
    }
    pub(crate) fn can_claim(&self, action: Action, now: u64) -> bool {
        self.awaiting(action) && now < self.external_deadline
    }
    pub fn observe(&mut self, a: Action, success: bool) -> bool {
        if self.inflight != Some(a) {
            return false;
        }
        self.inflight = None;
        self.events.push(Event::Settled(
            a,
            if success {
                Outcome::Confirmed
            } else {
                Outcome::Failed
            },
        ));
        if !success {
            self.discard_tail(Failure::Dependency);
        }
        self.advance(self.now);
        true
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Intent {
    pub id: u64,
    pub activation: u64,
    pub scene: Option<u64>,
}

impl Step {
    fn cancel(self, why: Failure) -> Event {
        match self {
            Step::Speech(c) => Event::Cancelled(c, why),
            Step::Effect(a) => Event::Settled(a, Outcome::Skipped(why)),
        }
    }
}
