use super::*;
use crate::profile::{Backups, Profile};

pub(super) const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:1234/v1/chat/completions";
fn initial_plan(revision: Id, label: &str, fixture: bool) -> Plan {
    Plan {
        revision,
        speaker: "speaker".into(),
        display: label.into(),
        route: Route {
            transport: Transport::Auto,
            websocket: false,
            provider: if fixture { "script" } else { "unconfigured" }.into(),
            protocol: "chat".into(),
            model: if fixture { "A" } else { "choose model" }.into(),
            endpoint: DEFAULT_ENDPOINT.parse().unwrap(),
        },
    }
}
impl Scratch {
    pub fn new() -> Result<Self> {
        Self::open(None)
    }
    pub(crate) fn profile(profile: Profile) -> Result<Self> {
        Self::open(Some(profile))
    }
    pub(crate) fn title(&self) -> String {
        self.profile.as_ref().map_or_else(
            || "H-next   ·   Temporary conversation".into(),
            |p| format!("H-next   ·   {}", p.name),
        )
    }
    fn open(profile: Option<Profile>) -> Result<Self> {
        let db = Host::new(profile.as_ref())?;
        let (prior, config, mix, (size, reduced), colors) = db.run(|h| {
            let (config, mix) = h.sound();
            Ok((
                h.db.resume_call()?,
                config,
                mix,
                h.db.preference::<(i32, bool)>("presentation")?
                    .unwrap_or((80, false)),
                h.db.preference::<style::Appearance>(style::KEY)?
                    .unwrap_or_default(),
            ))
        })?;
        let active = match prior {
            Some(id) => CallView::open(&db, id)?,
            None => CallView::new(&db, profile.is_none(), None)?,
        };
        let state = db.snapshot();
        let backups = match profile.clone() {
            Some(p) => db.run(move |h| Backups::new(&p, &h.db))?,
            None => Backups::default(),
        };
        let mut connections = connections::Panel::default();
        connections.list = db.run(|h| crate::provider::Connection::saved(&h.db))?;
        connections.start(&active.plan.route);
        let prose = prose::Panel::new(&db)?;
        let mut app = Self {
            prose,
            #[cfg(feature = "media")]
            media: Default::default(),
            connections,
            plugins: Default::default(),
            mic: None,
            dictated: Default::default(),
            files: Default::default(),
            finder: Default::default(),
            inspection: None,
            settings: None,
            map: None,
            db,
            sound: sound::Panel::new(config, mix),
            style: style::Panel::new(colors),
            active,
            parked: Default::default(),
            state,
            chrome: Default::default(),
            quick: Default::default(),
            placement: Default::default(),
            size: size.clamp(22, 160),
            reduced,
            profile,
            backups,
        };
        if prior.is_some() {
            app.schedule_backup()
        }
        if !app.state.status.is_empty() {
            app.active.status.clone_from(&app.state.status)
        }
        app.remember()?;
        app.refresh_fallback()?;
        app.composer_hints()?;
        app.load()?;
        Ok(app)
    }
    pub(super) fn schedule_backup(&mut self) {
        if let Err(e) = self.backups.start(false) {
            self.backups.status = e.to_string()
        }
    }
    pub(crate) fn poll_interval(&self) -> Option<std::time::Duration> {
        use std::time::Duration;
        if self.polling() {
            Some(Duration::from_millis(8))
        } else if self.needs_save() || self.style.save.is_some() || self.state.saving {
            Some(Duration::from_millis(100))
        } else if self.state.plugin.activation != 0 {
            // An idle helper can exit while it has no sound to render.
            Some(Duration::from_millis(250))
        } else {
            None
        }
    }
    fn polling(&self) -> bool {
        #[cfg(feature = "media")]
        if self.media.working() {
            return true;
        }
        self.finder.pending()
            || self.inspection.is_some()
            || self.active.prompts.resolving()
            || self.map.as_ref().is_some_and(map::View::loading)
            || self.active.card.probe.is_some()
            || self.sound.looking_up()
            || self.connections.looking_up()
            || self.plugins.busy()
            || self.state.ongoing
            || self.mic.is_some()
            || self.running()
            || self.backups.running()
            || self.files.running()
    }
    pub(super) fn remember(&mut self) -> Result<()> {
        let call = self.active.call;
        self.db.run(move |h| h.scope(call))?;
        self.state = self.db.snapshot();
        Ok(())
    }
    pub(super) fn persist_composer(&self) -> Result<()> {
        let call = self.active.call;
        let draft = self.active.composer.text();
        self.db.run(move |h| h.save_composer(call, &draft))
    }
    pub(super) fn take_view(&mut self, id: Id) -> Result<CallView> {
        let Some(parked) = self.parked.get(&id).filter(|p| p.edits.is_some()) else {
            let opened = CallView::open(&self.db, id)?;
            self.parked.remove(&id);
            return Ok(opened);
        };
        let saved = parked.saved_files;
        // Finish fallible reads before taking ownership of a local draft.
        let (row, deck, files, retired) = self.db.run(move |h| {
            let files = if saved > 0 {
                h.db.composer_files(id)?
            } else {
                vec![]
            };
            if files.len() != saved {
                return Err(Error::Invalid("Recalled attachments changed"));
            }
            Ok((
                h.db.locate(id)?,
                h.db.deck(id)?,
                files,
                h.db.setup(id)?.is_none_or(|s| s.retired),
            ))
        })?;
        let mut view = *self.parked.remove(&id).unwrap().edits.unwrap();
        view.files.splice(0..0, files);
        view.title = row.name;
        view.index = selected_index(&deck, row.selected);
        view.deck = deck;
        if retired {
            view.status = "Missing preset. Choose a replacement in Presets.".into();
        }
        Ok(view)
    }
    pub(super) fn persist_ui(&self) -> Result<()> {
        let layout = (self.size, self.reduced);
        self.db.run(move |h| h.db.prefer("presentation", &layout))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        self.cancel_mic();
        self.files.cancel();
        if self.profile.is_none() {
            return;
        }
        let draft = self.db.run(|h| {
            let draft = h.leave().unwrap_or_else(|_| h.returned());
            Ok(draft)
        });
        if let Ok(Some(draft)) = draft {
            self.restore(draft)
        }
        let _ = self.persist_composer();
        let _ = self.persist_ui();
        let _ = self.save_style();
        if !self.active.deck.is_empty() {
            self.schedule_backup()
        }
    }
}
/// Remember visited calls for navigation without retaining every presented
/// message, deck, branch preview or list of presets for the session.
pub(super) struct Parked {
    pub parent: Option<Id>,
    saved_files: usize,
    pub edits: Option<Box<CallView>>,
}
pub(super) fn selected_index(deck: &[Pair], selected: Option<Id>) -> usize {
    deck.iter()
        .position(|p| selected.is_some_and(|id| p.assistant >= id))
        .unwrap_or(deck.len().saturating_sub(1))
}
impl CallView {
    pub(super) fn park(mut self, saved_files: usize) -> Parked {
        let parent = self.parent;
        let panel_edits = self.prompts.park();
        // Returned queue files have already been journaled. Freshly
        // staged files stay in this process until the user sends them.
        let saved_files = saved_files.min(self.files.len());
        self.files.drain(..saved_files);
        self.deck = vec![];
        self.card = Card::default();
        self.hints = Default::default();
        if !self.setup {
            self.preview = Default::default();
        }
        let route = &self.plan.route;
        let pending_route = if matches!(route.provider.as_str(), "script" | "unconfigured") {
            !self.model.is_empty() || self.endpoint != DEFAULT_ENDPOINT
        } else {
            self.model != route.model || self.endpoint != route.endpoint.as_str()
        };
        let keep = panel_edits
            || pending_route
            || self.setup
            || self.browsing.is_some()
            || self.draft.has_work()
            || self.composer.has_work()
            || !self.composer.content.is_empty()
            || !self.files.is_empty()
            || self.review.is_some()
            || !self.query.is_empty();
        Parked {
            parent,
            saved_files,
            edits: keep.then(|| Box::new(self)),
        }
    }

    pub(super) fn new(db: &Host, fixture: bool, template: Option<Plan>) -> Result<Self> {
        let call = db.run(move |h| {
            let id = h.db.new_call(if fixture {
                "Scratch"
            } else {
                "New conversation"
            })?;
            let plan = if let Some(plan) = template.filter(|_| !fixture) {
                plan
            } else {
                let preset =
                    h.db.new_preset(if fixture { "Scratch" } else { "My prompts" })?;
                let initial =
                    "Speak directly to {{user}}. Avoid stage directions unless requested.";
                let rev = h.db.revise(preset, &document(initial, false))?;
                initial_plan(rev, "Assistant", fixture)
            };
            h.db.bind(id, &plan)?;
            Ok(id)
        })?;
        Self::open(db, call)
    }
    pub(super) fn open(db: &Host, call: Id) -> Result<Self> {
        let (row, b, doc, deck, state, files) = db.run(move |h| {
            let row = h.db.locate(call)?;
            // A JSONL transcript contains no trusted instructions or destination.
            // Even in scratch, require deliberate setup before sending.
            let b = match h.db.setup(call)? {
                Some(s) => s,
                None => {
                    let preset = h.db.new_preset(&row.name)?;
                    let revision = h.db.revise(preset, &document("", false))?;
                    h.db.bind(call, &initial_plan(revision, &row.name, false))?;
                    h.db.setup(call)?
                        .ok_or(Error::Invalid("Could not initialize the conversation"))?
                }
            };
            let doc = h.db.inspect(b.plan.revision)?;
            Ok((
                row,
                b,
                doc,
                h.db.deck(call)?,
                h.db.call_state(call)?,
                h.db.composer_files(call)?,
            ))
        })?;
        let draft = Draft::preset(doc);
        let index = selected_index(&deck, row.selected);
        let route = &b.plan.route;
        let (model, endpoint) = if matches!(route.provider.as_str(), "script" | "unconfigured") {
            (String::new(), DEFAULT_ENDPOINT.into())
        } else {
            (route.model.clone(), route.endpoint.to_string())
        };
        Ok(Self {
            prompts: Default::default(),
            files,
            parent: row.parent,
            review: None,
            query: String::new(),
            hit: None,
            call,
            preset: b.preset,
            browsing: None,
            plan: b.plan,
            draft,
            fallback: String::new(),
            composer: Draft::at_end(&state.draft),
            hints: Default::default(),
            setup: false,
            endpoint,
            model,
            status: if b.retired {
                "Missing preset. Choose a replacement in Presets.".into()
            } else {
                String::new()
            },
            preview: Default::default(),
            deck,
            index,
            card: Card::default(),
            title: row.name,
        })
    }
}
