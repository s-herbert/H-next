//! One explicit stereo lease. The first real consumer does not yet need a
//! general resource graph or a durable backend session.
#[cfg(feature = "media")]
pub(crate) mod media;
#[cfg(feature = "media")]
mod official;
mod package;
mod worker;
use crate::{
    output::{Gates, Output},
    tools::Entry,
};
use h_call::{
    audio::SECOND,
    lane::Action,
    store::{Error, Result, Store},
};
use h_sdk::{Manifest, Signal};
pub use package::{Package, Review};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;
use worker::{Event, Job, Worker};

const CATALOG_UNAVAILABLE: &str = "Cannot read the saved plugin list. All plugins are off.";
const DISABLE_UNSAVED: &str =
    "Plugin stopped for this session. It may start again when this profile opens.";

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Catalog {
    installed: BTreeMap<String, Package>,
    enabled: Option<String>,
}
impl Catalog {
    fn load(db: &Store) -> Result<Self> {
        let catalog = db.preference::<Self>("plugins")?.unwrap_or_default();
        if catalog.installed.len() > 32
            || !catalog
                .installed
                .iter()
                .all(|(id, v)| v.valid() && id == &v.manifest.id)
            || catalog
                .enabled
                .as_ref()
                .is_some_and(|id| !catalog.installed.contains_key(id))
        {
            return Err(Error::Invalid(CATALOG_UNAVAILABLE));
        }
        Ok(catalog)
    }
}
#[derive(Clone, Default)]
pub struct View {
    pub manifest: Option<Arc<Manifest>>,
    pub activation: u64,
    pub busy: bool,
    pub audible: bool,
    pub held: bool,
    pub can_hold: bool,
    pub status: String,
    pub gain: u32,
    pub peak: u32,
    pub problem: Option<&'static str>,
    pub catalog_unavailable: bool,
    pub disable_unsaved: bool,
}
#[derive(Default)]
pub struct Events {
    pub revoked: Option<u64>,
    pub delivery: Option<(Action, bool, String)>,
}
pub struct Rack {
    pub root: PathBuf,
    // None means unreadable. Only an explicit reset can replace that list.
    catalog: Option<Catalog>,
    disable_unsaved: bool,
    current: Option<Active>,
    exiting: Vec<mpsc::Receiver<()>>,
    gain: u32,
    problem: Option<&'static str>,
    latest: Events,
}
struct Active {
    manifest: Arc<Manifest>,
    activation: u64,
    worker: Worker,
    ready: bool,
    next: u64,
    requested: Option<Pending>,
    playing: Option<Signal>,
    anchor: u64,
    rate: u32,
}
struct Pending {
    action: Option<Action>,
    id: u64,
    state: Step,
    deadline: u64,
    checked: u64,
}
enum Step {
    Preparing,
    Waiting(Signal),
    Submitted { serial: u64, signal: Option<Signal> },
}
impl Active {
    fn resolve(&mut self, events: &mut Events, ok: bool, message: String) {
        if let Some(task) = self.requested.take()
            && let Some(action) = task.action
        {
            events.delivery = Some((action, ok, message))
        }
    }
    fn description(&self, gates: &Gates, paused: bool) -> String {
        if let Some(t) = &self.playing {
            let seconds =
                gates.pair_samples().saturating_sub(self.anchor) / u64::from(self.rate.max(1));
            let state = if paused || gates.pair_held() {
                "paused"
            } else {
                "playing"
            };
            format!(
                "{state}  ·  {}  ·  {}:{:02}",
                t.status,
                seconds / 60,
                seconds % 60
            )
        } else if !self.ready {
            "Starting…".into()
        } else {
            "off".into()
        }
    }
    fn receipt(&mut self, gates: &Gates, events: &mut Events) -> bool {
        let Some(Pending {
            state: Step::Submitted { serial, signal },
            ..
        }) = &self.requested
        else {
            return false;
        };
        if !gates.pair_ack(*serial) {
            return false;
        }
        self.playing = signal.clone();
        let message = self.playing.as_ref().map_or_else(
            || "Stereo signal fading out.".into(),
            |s| {
                if gates.pair_held() {
                    format!(
                        "Stereo settings accepted. Output remains paused. {}",
                        s.status
                    )
                } else {
                    format!("Stereo output accepted. {}", s.status)
                }
            },
        );
        self.resolve(events, true, message);
        true
    }
    fn update(
        &mut self,
        out: &mut Output,
        now: u64,
        paused: bool,
        events: &mut Events,
    ) -> std::result::Result<(), &'static str> {
        while let Some(event) = self.worker.poll()? {
            match event {
                Event::Ready => self.ready = true,
                Event::Result(id, value) => {
                    let Some(p) = &mut self.requested else {
                        continue;
                    };
                    if id != p.id || !matches!(p.state, Step::Preparing) {
                        continue;
                    }
                    if let Some(signal) = value {
                        p.state = Step::Waiting(signal)
                    } else {
                        self.resolve(events, false, "Plugin declined these arguments.".into());
                    }
                }
            }
        }
        if self.receipt(&out.controls, events) {
            return Ok(());
        }
        let Some(p) = &mut self.requested else {
            return Ok(());
        };
        if paused {
            p.deadline = p.deadline.saturating_add(now.saturating_sub(p.checked));
            p.checked = now;
            return Ok(());
        }
        p.checked = now;
        if now >= p.deadline {
            return Err("Plugin or stereo output did not confirm in time");
        }
        if let Step::Waiting(signal) = &p.state
            && let Some(device) = &mut out.device
        {
            let serial = device
                .tune(
                    signal.hz,
                    signal.level,
                    signal.ramp_ms,
                    p.action.map(|a| a.batch.turn),
                )
                .map_err(|_| "Plugin needs available stereo output")?;
            if self.playing.is_none() {
                self.anchor = out.controls.pair_samples()
            }
            self.rate = device.rate;
            p.state = Step::Submitted {
                serial,
                signal: Some(signal.clone()),
            };
            p.deadline = now + 2 * SECOND;
        }
        Ok(())
    }
}
impl Rack {
    pub fn open(db: &mut Store, root: PathBuf, rt: &Runtime, gates: &Gates) -> Self {
        let mut rack = Self {
            root,
            catalog: Catalog::load(db).ok(),
            disable_unsaved: false,
            current: None,
            problem: None,
            gain: 1000,
            latest: Events::default(),
            exiting: vec![],
        };
        if let Some(id) = rack.catalog.as_ref().and_then(|c| c.enabled.clone())
            && rack.enable(db, rt, gates, &id).is_err()
        {
            // A failed startup must also withdraw its saved permission.
            let _ = rack.clear_enabled(db);
            rack.problem = Some("Saved plugin unavailable. Review the installation.");
        }
        rack
    }
    fn catalog(&self) -> Result<&Catalog> {
        self.catalog
            .as_ref()
            .ok_or(Error::Invalid(CATALOG_UNAVAILABLE))
    }
    fn save(&mut self, db: &mut Store, catalog: Catalog, forget: Option<&str>) -> Result<()> {
        match forget {
            Some(key) => db.prefer_and_forget("plugins", &catalog, key)?,
            None => db.prefer("plugins", &catalog)?,
        }
        self.catalog = Some(catalog);
        self.disable_unsaved = false;
        self.problem = None;
        Ok(())
    }
    pub fn reset_catalog(&mut self, db: &mut Store) -> Result<()> {
        if self.catalog.is_some() {
            return Err(Error::Invalid("Plugin list is available"));
        }
        // A transient read error is never permission to discard a valid list.
        match Catalog::load(db) {
            Err(Error::Invalid(_)) => self.save(db, Catalog::default(), None),
            Err(e) => Err(e),
            Ok(_) => Err(Error::Invalid(
                "Plugin list recovered. Reopen this profile.",
            )),
        }
    }
    pub fn installed(&self) -> Vec<Package> {
        self.catalog
            .iter()
            .flat_map(|c| c.installed.values().cloned())
            .collect()
    }
    pub fn current(&self) -> Option<u64> {
        self.current.as_ref().map(|v| v.activation)
    }
    pub fn check_install(&self, package: &Package) -> Result<()> {
        let catalog = self.catalog()?;
        if !package.valid() || !package.manifest.compatible() {
            return Err(Error::Invalid("Invalid package"));
        }
        let id = &package.manifest.id;
        if self.current.as_ref().is_some_and(|v| &v.manifest.id == id) {
            return Err(Error::Invalid("Disable this plugin before replacing it"));
        }
        if catalog.installed.len() == 32 && !catalog.installed.contains_key(id) {
            return Err(Error::Invalid("32 plugins already installed"));
        }
        Ok(())
    }
    pub fn register(&mut self, db: &mut Store, package: Package) -> Result<Option<Package>> {
        self.check_install(&package)?;
        let mut catalog = self.catalog()?.clone();
        let id = &package.manifest.id;
        let previous = catalog.installed.insert(id.clone(), package.clone());
        if catalog.enabled.as_ref() == Some(id) {
            catalog.enabled = None;
        }
        self.save(db, catalog, None)?;
        Ok(previous.filter(|p| p != &package))
    }
    pub fn uninstall(&mut self, db: &mut Store, id: &str, forget: bool) -> Result<Package> {
        if self.current.as_ref().is_some_and(|v| v.manifest.id == id) {
            return Err(Error::Invalid("Disable this plugin before removing it"));
        }
        let mut catalog = self.catalog()?.clone();
        let package = catalog
            .installed
            .remove(id)
            .ok_or(Error::Invalid("Plugin is no longer installed"))?;
        if catalog.enabled.as_deref() == Some(id) {
            catalog.enabled = None;
        }
        let key = forget.then(|| format!("plugin_gain.{id}"));
        self.save(db, catalog, key.as_deref())?;
        Ok(package)
    }
    pub fn set_gain(
        &mut self,
        db: &mut Store,
        gates: &Gates,
        activation: u64,
        value: u32,
    ) -> Result<()> {
        let active = self
            .current
            .as_ref()
            .filter(|a| a.activation == activation)
            .ok_or(Error::Invalid("Plugin no longer active"))?;
        let value = value.min(1000);
        db.prefer(&format!("plugin_gain.{}", active.manifest.id), &value)?;
        gates.pair_gain(value);
        self.gain = value;
        Ok(())
    }
    pub fn enable(&mut self, db: &mut Store, rt: &Runtime, gates: &Gates, id: &str) -> Result<()> {
        if self.current.is_some() {
            return Err(Error::Invalid("Disable the current stereo plugin first"));
        }
        if self.exiting.len() >= 4 {
            return Err(Error::Invalid("Wait for previous processes to exit"));
        }
        let mut catalog = self.catalog()?.clone();
        let package = catalog
            .installed
            .get(id)
            .cloned()
            .ok_or(Error::Invalid("Install the plugin first"))?;
        if !package.manifest.compatible() {
            return Err(Error::Invalid("Plugin requires another SDK version"));
        }
        let gain = db
            .preference::<u32>(&format!("plugin_gain.{id}"))?
            .unwrap_or(1000)
            .min(1000);
        let activation = db.next_activation()?;
        catalog.enabled = Some(id.into());
        self.save(db, catalog, None)?;
        self.gain = gain;
        gates.pair_gain(gain);
        let worker = Worker::start(rt, self.root.clone(), package.clone(), activation);
        self.current = Some(Active {
            manifest: Arc::new(package.manifest),
            activation,
            worker,
            ready: false,
            next: 0,
            requested: None,
            playing: None,
            anchor: 0,
            rate: 0,
        });
        Ok(())
    }
    fn retire(&mut self, gates: &Gates) {
        if let Some(mut a) = self.current.take() {
            gates.revoke_pair();
            a.receipt(gates, &mut self.latest);
            a.resolve(&mut self.latest, false, "Plugin was retired.".into());
            self.latest.revoked = Some(a.activation);
            self.exiting.push(a.worker.close());
        }
    }
    pub fn disable(&mut self, db: &mut Store, gates: &Gates, activation: u64) -> Result<()> {
        if self.current() != Some(activation) {
            return Err(Error::Invalid("Plugin already changed"));
        }
        self.retire(gates);
        self.clear_enabled(db)
    }
    fn clear_enabled(&mut self, db: &mut Store) -> Result<()> {
        // Revoke first. Even if the write fails, the next catalog change
        // must carry the revocation instead of granting startup again.
        let catalog = self
            .catalog
            .as_mut()
            .ok_or(Error::Invalid(CATALOG_UNAVAILABLE))?;
        catalog.enabled = None;
        self.disable_unsaved = true;
        db.prefer("plugins", catalog)?;
        self.disable_unsaved = false;
        Ok(())
    }
    pub fn retry_disable(&mut self, db: &mut Store) -> Result<()> {
        if !self.disable_unsaved || self.current.is_some() {
            return Err(Error::Invalid("Plugin already changed"));
        }
        self.clear_enabled(db)
    }
    pub fn shutdown(&mut self, gates: &Gates) {
        self.retire(gates);
        let until = Instant::now() + Duration::from_millis(750);
        for done in self.exiting.drain(..) {
            let _ = done.recv_timeout(until.saturating_duration_since(Instant::now()));
        }
    }
    pub fn hold(&self, gates: &Gates, owner: u64, held: bool) -> Result<()> {
        let a = self
            .current
            .as_ref()
            .filter(|a| a.activation == owner)
            .ok_or(Error::Invalid("Plugin already changed"))?;
        if a.playing.is_none() || a.requested.is_some() {
            return Err(Error::Invalid("Signal is changing or off"));
        }
        gates.hold_pair(held);
        Ok(())
    }
    pub fn silence(&mut self, gates: &Gates) {
        gates.revoke_pair();
        if let Some(a) = &mut self.current {
            a.receipt(gates, &mut self.latest);
            a.resolve(
                &mut self.latest,
                false,
                "Stopped before output was confirmed.".into(),
            );
            a.playing = None;
        }
    }
    /// Withdraw unclaimed commands, including a retune or fade sitting
    /// in the ring. Do not revoke a signal the callback has already taken.
    pub fn interrupt(&mut self, turn: u64, gates: &Gates) -> Option<Action> {
        self.withdraw(gates, |t| t.batch.turn == turn)
    }
    pub fn withdraw(
        &mut self,
        gates: &Gates,
        matches: impl FnOnce(&Action) -> bool,
    ) -> Option<Action> {
        let a = self.current.as_mut()?;
        let action = a.requested.as_ref()?.action.filter(matches)?;
        if a.receipt(gates, &mut self.latest) {
            return None;
        }
        if let Step::Submitted { serial, .. } = a.requested.as_ref()?.state
            && !gates.withdraw_pair(serial)
        {
            // The callback won. Its late receipt still belongs to this turn.
            return None;
        }
        a.requested = None;
        Some(action)
    }
    pub fn needs_output(&self, gates: &Gates) -> bool {
        self.current.as_ref().is_some_and(|a| {
            a.playing.is_some()
                || gates.has_pair()
                || a.requested
                    .as_ref()
                    .is_some_and(|p| !matches!(p.state, Step::Preparing))
        })
    }
    pub fn polling(&self) -> bool {
        self.current.is_some() || !self.exiting.is_empty()
    }
    pub fn view(&self, gates: &Gates, paused: bool) -> View {
        let mut view = View {
            problem: if self.catalog.is_none() {
                Some(CATALOG_UNAVAILABLE)
            } else if self.disable_unsaved {
                Some(DISABLE_UNSAVED)
            } else {
                self.problem
            },
            catalog_unavailable: self.catalog.is_none(),
            disable_unsaved: self.disable_unsaved,
            ..Default::default()
        };
        if let Some(a) = &self.current {
            view.activation = a.activation;
            if a.ready {
                view.manifest = Some(a.manifest.clone());
            }
            view.status = a.description(gates, paused);
            view.busy = !a.ready || a.requested.is_some();
            view.audible = a.playing.is_some() || gates.has_pair();
            view.held = gates.pair_held();
            view.can_hold = a.playing.is_some() && !view.busy;
            view.gain = self.gain;
            view.peak = gates.pair_peak();
        }
        view
    }
    pub fn context(&self, gates: &Gates, paused: bool, o: &mut h_call::prompt::Observations) {
        if let Some(a) = self.current.as_ref().filter(|a| a.ready) {
            o.sampled.insert(a.manifest.variable(), a.activation);
            o.values
                .insert(a.manifest.variable(), a.description(gates, paused));
        }
    }
    pub fn entries(&self) -> Vec<Entry> {
        self.current
            .as_ref()
            .filter(|a| a.ready)
            .map(|a| {
                a.manifest
                    .tools
                    .iter()
                    .map(|spec| Entry {
                        package: a.manifest.id.clone(),
                        activation: a.activation,
                        spec: spec.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn apply(
        &mut self,
        activation: u64,
        name: &str,
        args: Value,
        action: Option<Action>,
        out: &mut Output,
        now: u64,
    ) -> Result<Option<String>> {
        let a = self
            .current
            .as_mut()
            .filter(|a| a.ready && a.activation == activation)
            .ok_or(Error::Invalid("Plugin permission expired"))?;
        let spec = a
            .manifest
            .tool(name)
            .filter(|v| v.accepts(&args))
            .ok_or(Error::Invalid("Invalid plugin action"))?;
        if a.requested.is_some() {
            return Err(Error::Invalid("Plugin busy"));
        }
        if action.is_some_and(|x| x.activation != a.activation) {
            return Err(Error::Invalid("Stale plugin activation"));
        }
        a.next += 1;
        let state = if spec.name == a.manifest.stop.tool {
            if a.playing.is_none() {
                return Ok(Some("Stereo output already off.".into()));
            }
            if out.controls.pair_held() {
                // Already silent. A fade would restart it on resume.
                self.silence(&out.controls);
                return Ok(Some("Paused stereo output stopped.".into()));
            }
            let Some(device) = &mut out.device else {
                self.silence(&out.controls);
                return Ok(Some("Stereo output stopped.".into()));
            };
            let serial = device.tune(
                a.playing.as_ref().unwrap().hz,
                0.,
                a.manifest.stop.fade_ms,
                action.map(|a| a.batch.turn),
            )?;
            Step::Submitted {
                serial,
                signal: None,
            }
        } else {
            a.worker.submit(Job {
                id: a.next,
                name: name.to_owned(),
                args,
            })?;
            Step::Preparing
        };
        self.problem = None;
        a.requested = Some(Pending {
            action,
            id: a.next,
            state,
            deadline: now + 8 * SECOND,
            checked: now,
        });
        Ok(None)
    }
    pub fn tick(&mut self, db: &mut Store, out: &mut Output, now: u64, paused: bool) -> Result<()> {
        self.exiting
            .retain(|r| matches!(r.try_recv(), Err(mpsc::TryRecvError::Empty)));
        if let Some(a) = &mut self.current
            && let Err(reason) = a.update(out, now, paused, &mut self.latest)
        {
            self.problem = Some(reason);
            let id = a.activation;
            self.disable(db, &out.controls, id)?;
        }
        Ok(())
    }
    pub fn events(&mut self) -> Events {
        std::mem::take(&mut self.latest)
    }
}

#[cfg(test)]
pub fn fixture() -> PathBuf {
    let root = std::env::var_os("H_NEXT_FIXTURE").map(PathBuf::from);
    root.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("target/packages/binaurals/manifest.hnext")
    })
}
#[cfg(test)]
mod tests;
