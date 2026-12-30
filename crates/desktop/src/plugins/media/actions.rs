//! Opt-in transport commands and transient inspection of the last frame
//! submitted for display. A model never supplies a path or a capture target.
use super::*;
use crate::tools::{Entry, Offer};
use h_call::{lane::Action, prompt::Route};
use h_sdk::{Field, Kind as Type, Tool};
use serde_json::Value;
use std::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

pub(super) const FRAME: &str = "inspect_video_frame";

pub(super) fn controls(member: Member, id: u64) -> Entry {
    let video = member == Member::Video;
    let fields=std::collections::BTreeMap::from([
        ("command".into(),Field{description:"Skip changes the current playlist item. Loop repeats the current item. Stop resets its position.".into(),required:true,
            kind:Type::Choice(["play","pause","stop","loop","unloop","volume","mute","unmute","skip_fwd","skip_back"].map(String::from).into())}),
        ("value".into(),Field{description:"Percentage, required only for volume.".into(),required:false,kind:Type::Number{min:0.,max:100.}})
    ]);
    Entry {
        package: member.id().into(),
        activation: id,
        spec: Tool {
            name: if video {
                "video_controls"
            } else {
                "audio_controls"
            }
            .into(),
            description: if video {
                "Control the user's current video."
            } else {
                "Control an audio track opened by the user."
            }
            .into(),
            fields,
            any_of: vec![],
            replayable: false,
        },
    }
}
#[derive(Clone, Default)]
pub struct Guard {
    players: [Option<u64>; DECKS],
    catalog_revision: u64,
    epochs: [u64; DECKS],
    grant: Option<u64>,
}

struct Presented {
    at: Instant,
    call: Id,
    epoch: u64,
    frame: Frame,
}

#[derive(Clone, Default)]
pub struct Displayed(Arc<Mutex<Option<Presented>>>);
impl Displayed {
    pub fn update(&self, call: Id, value: Option<(u64, Frame)>) {
        *self.0.lock().unwrap() = value.map(|(epoch, frame)| Presented {
            call,
            epoch,
            at: Instant::now(),
            frame,
        });
    }
}
pub(super) struct Grant {
    id: u64,
    route: Route,
    epoch: u64,
    started: Instant,
    claimed: bool,
}

pub struct Snapshot {
    grant: u64,
    png: Vec<u8>,
}
type Encoded = std::result::Result<Vec<u8>, &'static str>;
enum Wait {
    Inspect(u64, mpsc::Receiver<Encoded>),
    Start,
}
struct Pending {
    action: Action,
    slot: usize,
    epoch: u64,
    wait: Wait,
    deadline: u64,
    last: u64,
}
pub struct Receipt {
    pub action: Action,
    pub ok: bool,
    pub message: &'static str,
    pub snapshot: Option<Snapshot>,
}

#[derive(Default)]
pub(super) struct Actions {
    pub displayed: Displayed,
    serial: u64,
    pub(super) grant: Option<Grant>,
    pending: Vec<Pending>,
}
impl Actions {
    pub fn retire(&mut self, ids: &[u64]) {
        self.pending.retain(|p| !ids.contains(&p.action.activation));
    }
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.grant = None;
        self.displayed.update(0, None);
    }
    pub fn watch(&mut self, epoch: u64) {
        if self
            .grant
            .as_ref()
            .is_some_and(|g| g.epoch != epoch || g.started.elapsed() > Duration::from_secs(300))
        {
            self.grant = None;
        }
    }
    pub fn label(&self) -> Option<String> {
        self.grant.as_ref().map(|g| g.route.model.clone())
    }
}
impl Player {
    pub fn displayed(&self) -> Displayed {
        self.actions.displayed.clone()
    }
    pub fn permission(&mut self, call: Id, epoch: u64, route: Option<Route>) -> Result<()> {
        if self.call != Some(call) {
            return Err(Error::Invalid("Call changed"));
        }
        self.actions.grant = None;
        if let Some(route) = route {
            if !self.current(call, epoch) {
                return Err(Error::Invalid("Wait for the current video"));
            }
            self.actions.serial += 1;
            self.actions.grant = Some(Grant {
                id: self.actions.serial,
                route,
                epoch,
                started: Instant::now(),
                claimed: false,
            })
        }
        Ok(())
    }
    fn granted(&self, route: &Route) -> Option<u64> {
        self.actions
            .grant
            .as_ref()
            .filter(|g| {
                &g.route == route
                    && g.epoch == self.decks[0].epoch
                    && g.started.elapsed() <= Duration::from_secs(300)
            })
            .map(|g| g.id)
    }
    pub fn guard(&self, mut offer: Offer, route: &Route) -> Offer {
        offer.media = Guard {
            catalog_revision: self.library.revision(),
            players: std::array::from_fn(|i| self.owner(Member::deck(i))),
            epochs: std::array::from_fn(|i| self.decks[i].epoch),
            grant: self.granted(route),
        };
        self.restrict(offer, route)
    }
    pub fn restrict(&self, mut offer: Offer, route: &Route) -> Offer {
        offer.tools.retain(|_, entry| {
            if entry.package != Member::Library.id() {
                return true;
            }
            if offer.media.catalog_revision != self.library.revision() {
                return false;
            }
            let slot = match entry.spec.name.as_str() {
                "play_audio" => 1,
                "play_video" => 0,
                _ => return true,
            };
            self.owner(Member::deck(slot))
                .is_some_and(|id| Some(id) == offer.media.players[slot])
        });
        if offer.media.grant.is_none() || offer.media.grant != self.granted(route) {
            offer
                .tools
                .retain(|_, t| t.spec.name != FRAME || t.package != Member::Video.id());
            offer.media.grant = None;
        }
        offer
    }
    /// Called only at handoff to the provider worker. A consumed grant
    /// cannot be used by a later round, retry, steer or resumed conversation.
    /// Keep the scoped bytes until the next request is actually recorded.
    /// A retry rechecks the source, account and grant timeout.
    pub fn continue_with(
        &mut self,
        db: &mut Store,
        previous: &h_call::store::Attempt,
        data: Option<&mut Snapshot>,
    ) -> Result<Option<h_call::store::Attempt>> {
        let eligible = data.filter(|d| self.granted(previous.route()) == Some(d.grant));
        let granted = eligible.is_some();
        let next = db.continue_with(previous, eligible.map(|d| &mut d.png))?;
        if granted {
            self.actions.grant = None;
        }
        Ok(next)
    }
    pub fn revoke_route(&mut self, changed: impl FnOnce(&Route) -> bool) {
        if self
            .actions
            .grant
            .as_ref()
            .is_some_and(|g| changed(&g.route))
        {
            self.actions.grant = None;
        }
    }
    pub fn revoke(&mut self, guard: &Guard) {
        if self.actions.grant.as_ref().map(|g| g.id) == guard.grant {
            self.actions.grant = None
        }
    }
    pub fn play_item(
        &mut self,
        call: Id,
        slot: usize,
        id: u32,
        output: &Output,
        now: u64,
    ) -> Result<()> {
        if !self.enabled().library || !self.enabled().slot(slot) {
            return Err(Error::Invalid("Media plugin disabled"));
        }
        let path = self.library.resolve(id, slot == 0)?;
        let len = self.decks[slot].list.items.len();
        self.change(call, slot, Command::Load(vec![path], false), output, now)?;
        if len > 0 {
            self.change(call, slot, Command::Choose(len), output, now)?;
        }
        Ok(())
    }
    pub fn apply(
        &mut self,
        guard: &mut Guard,
        task: Action,
        args: (&str, &Value),
        output: &Output,
        now: u64,
    ) -> Result<Option<String>> {
        let (name, args) = args;
        let call = self
            .call
            .ok_or(Error::Invalid("No player in this conversation"))?;
        if self.actions.pending.len() >= 8 {
            return Err(Error::Invalid("Media controls busy"));
        }
        if !self.owns(task.activation) {
            return Err(Error::Invalid("Media plugin unavailable"));
        }
        let library = Some(task.activation) == self.owner(Member::Library);
        if library && guard.catalog_revision != self.library.revision() {
            return Err(Error::Invalid("Library changed during this turn"));
        }
        if library && !matches!(name, "play_audio" | "play_video") {
            return self.library.query(name, args).map(Some);
        }
        let slot = match name {
            FRAME | "video_controls" | "play_video" => 0,
            "audio_controls" | "play_audio" => audio::slot(args)?,
            _ => return Err(Error::Invalid("Unknown player command")),
        };
        let owner = self.owner(Member::deck(slot));
        if owner.is_none()
            || owner != guard.players[slot]
            || (!library && Some(task.activation) != owner)
        {
            return Err(Error::Invalid("Player activation changed"));
        }
        let d = &self.decks[slot];
        if d.epoch != guard.epochs[slot] {
            return Err(Error::Invalid("Source changed during this turn"));
        }
        if !library && d.list.current().is_none() {
            return Err(Error::Invalid("No local file open in this player"));
        }
        let wait = if library {
            let id = args["id"]
                .as_u64()
                .and_then(|i| u32::try_from(i).ok())
                .ok_or(Error::Invalid("Missing catalog ID"))?;
            self.play_item(call, slot, id, output, now)?;
            guard.epochs[slot] = self.decks[slot].epoch;
            Wait::Start
        } else if Some(task.activation) == self.owner(Member::Video) && name == FRAME {
            let grant = self
                .actions
                .grant
                .as_ref()
                .filter(|g| {
                    !g.claimed
                        && Some(g.id) == guard.grant
                        && g.epoch == d.epoch
                        && g.started.elapsed() <= Duration::from_secs(300)
                })
                .ok_or(Error::Invalid("Frame permission expired"))?
                .id;
            let frame = self
                .actions
                .displayed
                .0
                .lock()
                .unwrap()
                .as_ref()
                .filter(|p| {
                    p.call == call
                        && p.epoch == d.epoch
                        && if d.state(&output.controls).running {
                            p.at.elapsed() < Duration::from_millis(750)
                        } else {
                            d.picture
                                .as_ref()
                                .is_some_and(|f| f.pts_us == p.frame.pts_us)
                        }
                })
                .map(|p| p.frame.clone())
                .ok_or(Error::Invalid("No current frame on display"))?;
            let (tx, rx) = mpsc::sync_channel(1);
            self.change(call, slot, Command::Pause, output, now)?;
            // Leave the frozen image on display. A subsequent play starts
            // a new generation and invalidates the capture.
            self.decks[0].picture = Some(frame.clone());
            std::thread::Builder::new()
                .name("source-frame".into())
                .spawn(move || {
                    let _ = tx.send(decode::snapshot_png(&frame));
                })?;
            self.actions.grant.as_mut().unwrap().claimed = true;
            Wait::Inspect(grant, rx)
        } else {
            let cmd = match args["command"].as_str() {
                Some("play") => Command::Play,
                Some("pause") => Command::Pause,
                Some("stop") => Command::Stop,
                Some("loop") => Command::Loop(Repeat::One),
                Some("unloop") => Command::Loop(Repeat::Off),
                Some("mute") => Command::Mute(true),
                Some("unmute") => Command::Mute(false),
                Some("volume") => Command::Volume(
                    (args["value"]
                        .as_f64()
                        .filter(|x| (0.0..=100.0).contains(x))
                        .ok_or(Error::Invalid("Volume requires a percentage"))?
                        * 10.)
                        .round() as u32,
                ),
                Some("skip_fwd") => Command::Next,
                Some("skip_back") => Command::Prev,
                _ => return Err(Error::Invalid("Unsupported player command")),
            };
            let start = matches!(cmd, Command::Play | Command::Next | Command::Prev);
            self.change(call, slot, cmd, output, now)?;
            guard.epochs[slot] = self.decks[slot].epoch;
            if !start || !self.decks[slot].state(&output.controls).waiting {
                return Ok(Some("Player setting applied.".to_owned()));
            }
            Wait::Start
        };
        self.actions.pending.push(Pending {
            action: task,
            slot,
            epoch: self.decks[slot].epoch,
            wait,
            deadline: now + 12 * SECOND,
            last: now,
        });
        Ok(None)
    }
    pub fn receipts(&mut self, controls: &Gates, now: u64, paused: bool) -> Vec<Receipt> {
        let mut receipts = Vec::new();
        let grant = self.actions.grant.as_ref().map(|g| g.id);
        self.actions.pending.retain_mut(|p|{
            if paused{p.deadline=p.deadline.saturating_add(now.saturating_sub(p.last))}
            p.last=now;
            let d=&self.decks[p.slot];
            let mut snapshot=None;
            let result=if d.epoch!=p.epoch{Err("Player source changed")}
            else if now>p.deadline{Err("Player did not confirm in time")}
            else{match &p.wait{
                Wait::Start=>{
                    let state=d.state(controls);
                    if let Some(e)=state.error{Err(e)}else if state.waiting{return true}
                    else if state.running||state.done{Ok("Playback started.")}
                    else{Err("Playback stopped before confirmation")}
                }
                Wait::Inspect(id,rx) if grant==Some(*id)=>match rx.try_recv(){
                    Ok(Ok(png))=>{
                        snapshot=Some(Snapshot{grant:*id,png});
                        Ok("Video paused. Use the source image only if it accompanies this result.")
                    },
                    Ok(Err(e))=>Err(e),Err(mpsc::TryRecvError::Disconnected)=>Err("Frame worker stopped"),
                    Err(mpsc::TryRecvError::Empty)=>return true
                },
                Wait::Inspect(..)=>Err("Frame permission expired")
            }};
            receipts.push(Receipt{action:p.action,ok:result.is_ok(),message:result.unwrap_or_else(|e|e),snapshot});
            false
        });
        receipts
    }
}
