use crate::timing::stamp;
use crate::{
    editor::Draft,
    host::{Host, Snapshot},
};
use h_call::{prompt::*, store::*};
use iced_wgpu::{
    Renderer,
    core::{Element, Length::Fill, Theme},
};
use iced_widget::{container, row, scrollable, text, text_editor};

#[cfg(test)]
use std::time::Instant;
mod chrome;
mod composer;
mod connections;
mod deck;
pub(crate) mod files;
mod find;
mod inspection;
pub(crate) mod look;
mod map;
#[cfg(feature = "media")]
mod media;
mod placement;
mod plugins;
mod profile;
mod prompts;
mod prose;
mod query;
mod quick;
pub(crate) mod reader;
mod review;
pub(crate) mod settings;
mod sound;
mod stage;
mod style;
#[cfg(test)]
mod tests;
mod workspace;
use review::{Action, Target};

#[derive(Debug, Clone)]
pub enum Input {
    #[cfg(feature = "media")]
    Media(media::Control),
    Plugin(plugins::Control),
    Connection(connections::Control),
    Quick(quick::Control),
    Dictate,
    CancelMic,
    Prompt(prompts::Control),
    Prose(prose::Control),
    Navigate(map::Action),
    Files(files::Action),
    Sound(sound::Control),
    Settings(settings::Control),
    Focus,
    Section(settings::Page),
    ReturnToStage,
    Search,
    PanelScroll,
    ToggleHidden(Id),
    DeleteReply(Id),
    Style(style::Control),
    CaptionSize(i32),
    Gesture(placement::Gesture),
    Motion(bool),
    Review(Action),
    #[cfg(test)]
    Compose(String),
    Write(composer::Change),
    Paste(bool),
    Send,
    Retry,
    Page(isize),
    Swipe(isize),
    NewCall,
    Switch,
    Query(String),
    Find(isize),
    Stop,
    Pause,
    HoldDialogue,
    Recall,
    Replay,
    CachedReplay(Id),
    Skip,
    Speak,
    Responses(Transport),
    Inspect,
    Setup,
    Edit(text_editor::Action),
    Undo,
    Redo,
    Reorder,
    Revision(isize),
    Complete,
    Save,
    Endpoint(String),
    Model(String),
    Script(bool),
    Local,
    Preview,
}

/// An import or a branch jump can select an input without a corresponding
/// pair. Keep the real generation anchor separate from the closest reply.
struct Anchor {
    id: Id,
    role: Role,
    preview: String,
    original: Option<String>,
}
fn preview_input(body: &str, query: Option<&str>) -> Result<(String, Option<String>)> {
    let mut normalized = body.split_whitespace().flat_map(|w| w.chars().chain([' ']));
    let mut short = normalized.by_ref().take(80).collect::<String>();
    if normalized.nth(1).is_some() {
        short.push('…');
    } else {
        short.truncate(short.trim_end().len());
    }
    if let Some(q) = query
        && let Some(excerpt) = match_excerpt(body, q)?
    {
        Ok((excerpt, Some(short)))
    } else {
        Ok((short, None))
    }
}
#[derive(Default)]
struct Card {
    hidden: bool,
    cached: bool,
    probe: Option<crate::voice::CacheProbe>,
    user: String,
    original_user: Option<String>,
    anchor: Option<Anchor>,
    answer: String,
    seen: Option<prose::Seen>,
    projected: std::cell::OnceCell<std::sync::Arc<str>>,
    label: String,
    hits: Vec<std::ops::Range<usize>>,
    movement: Option<deck::Move>,
    alternatives: Vec<Id>,
    position: usize,
}

impl Card {
    fn input(&self, pair: Option<&Pair>) -> Option<Id> {
        match self.anchor.as_ref() {
            Some(a) => (a.role == Role::User).then_some(a.id),
            None => pair.and_then(|p| p.user),
        }
    }
}

/// Only cache non-secret panes. Switching calls drops their widget state.
/// Draft contents, cursor and scrolling live in the corresponding call.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pane {
    Call,
    Prompts,
    Settings,
    #[default]
    Other,
    Workspace(settings::Page),
}

pub struct Scratch {
    #[cfg(feature = "media")]
    media: media::Panel,
    mic: Option<crate::dictation::Session>,
    dictated: crate::dictation::Status,
    files: files::Files,
    settings: Option<settings::Search>,
    finder: find::Finder,
    inspection: Option<inspection::Pending>,
    map: Option<map::View>,
    profile: Option<crate::profile::Profile>,
    backups: crate::profile::Backups,
    connections: connections::Panel,
    prose: prose::Panel,
    plugins: plugins::Panel,
    sound: sound::Panel,
    style: style::Panel,
    db: Host,
    active: CallView,
    parked: std::collections::BTreeMap<Id, profile::Parked>,
    state: Snapshot,
    quick: quick::Quick,
    chrome: chrome::Chrome,
    placement: placement::Placement,
    size: i32,
    reduced: bool,
}

struct CallView {
    prompts: prompts::Panel,
    files: Vec<(String, Vec<u8>)>,
    title: String,
    review: Option<review::Review>,
    parent: Option<Id>,
    query: String,
    hit: Option<Id>,
    call: Id,
    preset: Id,
    browsing: Option<Id>,
    plan: Plan,
    draft: Draft,
    fallback: String,
    composer: Draft,
    hints: composer::Hints,
    setup: bool,
    endpoint: String,
    model: String,
    status: String,
    preview: std::sync::Arc<str>,
    deck: Vec<Pair>,
    index: usize,
    card: Card,
}
fn document(s: &str, history_first: bool) -> Preset {
    let mut blocks = vec![
        Block::new(
            1,
            "Instructions",
            Kind::Instruction {
                role: Role::System,
                text: s.into(),
            },
        ),
        Block::new(
            2,
            "Conversation",
            Kind::History {
                welcome: String::new(),
            },
        ),
    ];
    if history_first {
        blocks.swap(0, 1)
    }
    Preset {
        tools: Default::default(),
        local_only: true,
        blocks,
        ..Default::default()
    }
}
impl Scratch {
    #[cfg(test)]
    pub(crate) fn has_cue(&self) -> bool {
        self.state.cue.is_some()
    }
    pub fn running(&self) -> bool {
        self.state.busy() || self.active.review.as_ref().is_some_and(|r| r.running())
    }
    pub(crate) fn modifier(&mut self, held: bool) {
        self.placement.modifier = held;
    }
    pub(crate) fn pause_from_recovery(&mut self) {
        if let Err(e) = self.db.run(|h| h.pause()).and_then(|_| self.poll()) {
            self.active.status = e.to_string();
        }
    }
    pub(crate) fn stop_from_recovery(&mut self) {
        self.cancel_mic();
        // Bypass modal dismissal and target the controller's current turn.
        self.db.stops().turn();
    }
    pub(crate) fn recovery_text(&self) -> (&str, bool) {
        let text = if self.pane().1 == Pane::Call {
            self.displayed()
        } else {
            ""
        };
        (text, self.state.paused)
    }
    pub(crate) fn stop_signal(&mut self) {
        let live = self.db.snapshot();
        if live.plugin.activation != 0 {
            self.update(Input::Plugin(plugins::Control::Off(live.plugin.activation)));
        }
    }
    pub(crate) fn pane(&self) -> (Id, Pane) {
        let pane = if self.finding_setting() {
            Pane::Settings
        } else if !self.editing() {
            Pane::Call
        } else if self.active.setup
            && self.active.prompts.tab == prompts::Tab::Prompts
            && !self.sound.open
            && !self.plugins.open
            && !self.files.open
            && !self.files.running()
            && self.map.is_none()
            && self.active.review.is_none()
        {
            #[cfg(feature = "media")]
            if self.media.open {
                return (self.active.call, Pane::Other);
            }
            Pane::Prompts
        } else if let Some(page) = self.workspace_page() {
            Pane::Workspace(page)
        } else {
            Pane::Other
        };
        (self.active.call, pane)
    }
    #[cfg(test)]
    pub(crate) fn open_prompt_editor(&mut self) {
        self.update(Input::Prompt(prompts::Control::Show(prompts::Tab::Prompts)));
    }
    #[cfg(test)]
    pub(crate) fn prompt_text(&self) -> String {
        self.active.draft.text()
    }
    pub fn editing(&self) -> bool {
        #[cfg(feature = "media")]
        if self.media.open {
            return true;
        }
        self.finding_setting()
            || self.map.is_some()
            || self.plugins.open
            || self.files.open
            || self.files.running()
            || self.active.setup
            || self.sound.open
            || self.active.review.is_some()
    }
    fn close_setup(&mut self) {
        self.connections.clear();
        self.cancel_inspection();
        self.active.prompts.cancel_context();
        self.active.setup = false;
    }
    fn reset_call_controls(&mut self) {
        self.cancel_inspection();
        self.plugins.open = false;
        self.map = None;
        self.placement = Default::default();
        self.chrome.reset();
        self.settings = None;
        self.quick = Default::default();
        self.files = Default::default();
        self.connections.clear();
        #[cfg(feature = "media")]
        {
            self.media = Default::default();
        }
        self.cancel_mic();
    }
    // Save the departing call first. If a draft or playlist write fails,
    // the sidequest and its review must still belong to the same view.
    fn prepare_switch<T: Send + 'static>(
        &mut self,
        commit: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<(usize, T)> {
        self.forget_find();
        self.reset_call_controls();
        let leave = (|| {
            if let Some(draft) = self.db.run(|h| h.leave())? {
                self.restore(draft);
            }
            let id = self.active.call;
            let draft = self.active.composer.text();
            self.db.run(move |h| {
                h.save_composer(id, &draft)?;
                let saved = h.db.composer_file_count(id)?;
                Ok((saved, commit(&mut h.db)?))
            })
        })();
        self.state = self.db.snapshot();
        leave
    }
    fn switch_to(&mut self, next: CallView) -> Result<()> {
        self.switch_with(next, |_| Ok(()))
    }
    fn switch_with(
        &mut self,
        next: CallView,
        commit: impl FnOnce(&mut Store) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let saved = match self.prepare_switch(commit) {
            Ok((n, ())) => n,
            Err(e) => {
                self.parked.insert(next.call, next.park(0));
                return Err(e);
            }
        };
        self.install_view(next, saved)
    }
    fn install_view(&mut self, next: CallView, saved: usize) -> Result<()> {
        self.active.review = None;
        let old = std::mem::replace(&mut self.active, next);
        self.parked.insert(old.call, old.park(saved));
        self.load_call()
    }
    fn load_call(&mut self) -> Result<()> {
        self.connections.start(&self.active.plan.route);
        self.remember()?;
        if self.active.setup {
            self.refresh_prompts(false)?;
        }
        self.refresh_fallback()?;
        self.refresh_hints()?;
        self.load()
    }
    fn select_pair(&mut self, index: usize) -> Result<()> {
        if let Some(pair) = self.active.deck.get(index) {
            self.db.select(self.active.call, pair.assistant)?;
        }
        // The index is also the command target for Edit, Retry and Replay.
        // Keep it on the visible reply if the selection write fails.
        self.active.index = index;
        self.load()
    }
    fn clear_hit(&mut self) {
        if self.active.hit.take().is_some() {
            let c = &mut self.active.card;
            c.hits.clear();
            if let Some(original) = c.original_user.take() {
                c.user = original;
            }
            if let Some(a) = &mut c.anchor
                && let Some(original) = a.original.take()
            {
                a.preview = original;
            }
        }
    }
    fn remap_matches(&mut self) -> Result<()> {
        let card = &mut self.active.card;
        card.hits.clear();
        if let Some(hit) = self.active.hit
            && self
                .active
                .deck
                .get(self.active.index)
                .is_some_and(|p| p.assistant == hit)
        {
            let raw = highlights(&card.answer, &self.active.query)?;
            if !raw.is_empty() {
                let (text, hits) = self.prose.project(&card.answer, &raw);
                let _ = card.projected.set(text);
                card.hits = hits;
                if card.hits.is_empty() {
                    self.active.status =
                        "Match hidden by display rules. Edit reply shows the original.".into();
                }
            }
        }
        Ok(())
    }
    fn load(&mut self) -> Result<()> {
        let pair = self.active.deck.get(self.active.index).copied();
        let call = self.active.call;
        let hit = self.active.hit;
        let query = hit.map(|_| self.active.query.clone()).unwrap_or_default();
        let pending = self
            .state
            .unsaved_reply
            .as_ref()
            .filter(|(id, _)| pair.is_some_and(|p| p.assistant == *id));
        // Stop must be able to flush the visible line without a disk read.
        // After paging, load this pair's user preview and swipe IDs before
        // overlaying the newer reply on the older SQLite row.
        let visible = &mut self.active.card;
        if let Some((id, prefix)) = pending
            && visible.alternatives.get(visible.position) == Some(id)
            && visible.anchor.is_none()
        {
            visible.deliver(None, prefix);
            return Ok(());
        }
        let pending = pending.map(|(_, text)| text.clone());
        self.active.card = self.db.run(move |h| {
            let mut card = Card::default();
            if let Some(id) = h.db.selected(call)?
                && pair.is_none_or(|p| p.assistant != id && p.user != Some(id))
            {
                let m = h.db.message(id)?;
                if m.role != Role::Assistant {
                    let (preview, original) =
                        preview_input(&m.text, (hit == Some(id)).then_some(query.as_str()))?;
                    card.anchor = Some(Anchor {
                        id,
                        role: m.role,
                        preview,
                        original,
                    });
                }
            }
            let Some(pair) = pair else {
                return Ok(card);
            };
            if let Some(id) = pair.user {
                (card.user, card.original_user) = preview_input(
                    &h.db.message(id)?.text,
                    (hit == Some(id)).then_some(query.as_str()),
                )?;
            }
            let message = h.db.message(pair.assistant)?;
            let (answer, probe) = match pending {
                Some(text) => (text.to_string(), None),
                None => (message.text, h.cache_probe(pair.assistant)),
            };
            let alternatives = h.db.swipes(pair.assistant)?;
            let position = alternatives
                .iter()
                .position(|id| *id == pair.assistant)
                .unwrap_or(0);
            let label =
                h.db.attribution(pair.assistant)?
                    .map(|p| {
                        format!(
                            "{} / {}   ·   revision {}   ·   {}",
                            p.provider, p.model, p.revision, p.state
                        )
                    })
                    .unwrap_or_default();
            Ok(Card {
                hidden: message.hidden,
                probe,
                answer,
                label,
                alternatives,
                position,
                ..card
            })
        })?;
        self.remap_matches()
    }
    fn refresh(&mut self, reply: Id) -> Result<()> {
        self.active.deck = self.db.deck(self.active.call)?;
        self.active.index = self
            .active
            .deck
            .iter()
            .position(|p| p.assistant == reply)
            .ok_or(Error::Invalid("reply missing from deck"))?;
        self.load()
    }
    pub(crate) fn start_log(&self, path: &std::path::Path) -> Result<crate::timing::Log> {
        self.db.start_log(path)
    }
    pub(crate) fn caption_drawn(&self, draw: u64, refresh: u64) {
        let tap = self.db.timing();
        if tap.active()
            && !self.editing()
            && !self.state.caption_hidden
            && let Some(visible) = self.active.deck.get(self.active.index)
            && Some(visible.assistant) == self.state.presenting()
            && let Some(cue) = &self.state.cue
        {
            tap.draw(self.state.voice_epoch, cue, draw, refresh)
        }
    }
    pub(crate) fn display_feedback(&self, ns: u64) {
        self.db.display_feedback(ns)
    }
    pub(crate) fn refresh_stage(&mut self) {
        if !self.state.ongoing && !self.running() {
            return;
        }
        // The FIFO can block acquisition. Re-sample after it returns
        // without letting a stale window switch calls or submit commands.
        self.db.stage(&mut self.state);
        #[cfg(feature = "media")]
        self.media.retain_presented(&mut self.state.media);
    }
    pub(crate) fn window_state(&self, state: String, dims: String) {
        let _ = self.db.request(move |h| {
            h.window = Some((state, dims));
            Ok(())
        });
    }
    fn can_stop_voice(&self) -> bool {
        self.state.speaking
            && self.state.active.is_some()
            && self.state.replay.is_none()
            && !self.state.checking_voice
    }
    pub fn queued(&self) -> bool {
        self.state.ticket.is_some()
    }
    fn restore(&mut self, draft: DraftInput) {
        let mut combined = draft.text;
        if !self.active.composer.content.is_empty() {
            if !combined.is_empty() {
                combined.push(' ');
            }
            combined.push_str(&self.active.composer.text());
        }
        self.active.composer.set_text(&combined);
        self.composer_dirty();
        if let Err(e) = self.composer_hints() {
            self.active.status = e.to_string();
        }
        self.active.files.splice(0..0, draft.files);
    }
    fn staged_count(&self) -> usize {
        let n = self.active.files.len();
        #[cfg(feature = "media")]
        let n = n + usize::from(self.media.attached.is_some());
        n
    }
    fn start(&mut self, source: Source) -> Result<()> {
        let expected = self.state.active;
        let ticket = self.state.ticket;
        if expected.is_some() && matches!(source, Source::Retry(_)) {
            return Ok(());
        }
        let call = self.active.call;
        let text = self.active.composer.text();
        if matches!(source, Source::Selected)
            && ticket.is_none()
            && text.trim().is_empty()
            && self.staged_count() == 0
        {
            return Ok(());
        }
        if expected.is_none() && self.active.plan.route.provider == "unconfigured" {
            // Choosing a first destination must not send an existing draft
            // or attachment. Sending again is a separate user action.
            self.open_page(settings::Page::Setup(prompts::Tab::Model))?;
            return Err(Error::Invalid("No model selected"));
        }
        let files = if ticket.is_none() && matches!(source, Source::Selected) {
            self.active.files.clone()
        } else {
            vec![]
        };
        #[cfg(feature = "media")]
        let (files, tap) = {
            let mut files = files;
            let mut tap = None;
            if matches!(source, Source::Selected)
                && let Some((epoch, _, data)) = &self.media.attached
            {
                if expected.is_some() {
                    return Err(Error::Invalid(
                        "Send a video frame when this turn is finished",
                    ));
                }
                if self.staged_count() > 8
                    || files.iter().map(|x| x.1.len()).sum::<usize>() + data.len()
                        > 32 * 1024 * 1024
                {
                    return Err(Error::Invalid("At most eight files and 32 MiB per draft"));
                }
                tap = Some(*epoch);
                files.push(("image/png".to_owned(), data.clone()));
            }
            (files, tap)
        };
        if files.len() > 8
            || files.iter().map(|(_, data)| data.len()).sum::<usize>() > 32 * 1024 * 1024
        {
            return Err(Error::Invalid("At most eight files and 32 MiB per draft"));
        }
        let state = self.db.run(move |h| {
            #[cfg(feature = "media")]
            if let Some(epoch) = tap {
                h.valid_frame(call, epoch)?;
            }
            h.enter(call, source, expected, ticket, DraftInput { text, files })
        })?;
        if ticket.is_none() && matches!(source, Source::Selected) {
            self.active.composer = Draft::new("");
            self.active.hints = Default::default();
            self.active.files.clear();
            #[cfg(feature = "media")]
            {
                self.media.attached = None;
            }
        }
        self.active.status.clear();
        self.state = state;
        self.persist_composer()?;
        self.schedule_backup();
        if expected.is_none() || ticket.is_some() {
            self.refresh(self.state.reply.unwrap())?;
        }
        Ok(())
    }
    pub fn tick(&mut self) {
        self.backups.poll();
        if self
            .style
            .save
            .is_some_and(|t| t <= std::time::Instant::now())
            && let Err(e) = self.save_style()
        {
            self.active.status = e.to_string();
        }
        if let Err(e) = self.poll() {
            self.active.status = e.to_string();
        }
    }
    pub(crate) fn cancel_mic(&mut self) {
        if self.mic.take().is_some() {
            self.active.status = "Dictation cancelled".into()
        }
        self.dictated = Default::default();
    }
    fn poll(&mut self) -> Result<()> {
        // A profile write must not prevent delivery, Stop, or a pending
        // editor update from reaching this window.
        if self.flush_composer().is_err() {
            self.active.status = "Draft unsaved. Retrying.".into();
        }
        #[cfg(feature = "media")]
        self.poll_media()?;
        if let Some(mic) = &self.mic {
            self.dictated = mic.status();
            if self.dictated.done {
                self.mic = None;
                let phrase = self.dictated.words.trim();
                if !phrase.is_empty() {
                    let mut line = self.active.composer.text();
                    if !line.is_empty() && !line.ends_with(char::is_whitespace) {
                        line.push(' ');
                    }
                    line.push_str(phrase);
                    self.active.composer.set_text(&line);
                    self.composer_dirty();
                    self.composer_hints()?;
                }
                self.active.status = self.dictated.label.into();
                self.dictated = Default::default();
            }
        }
        self.sound.poll();
        self.connections.poll();
        if let Some(hit) = self
            .active
            .card
            .probe
            .as_mut()
            .and_then(crate::voice::CacheProbe::poll)
        {
            self.active.card.cached = hit;
            self.active.card.probe = None;
        }
        self.poll_plugins()?;
        self.poll_files()?;
        self.poll_find()?;
        self.poll_inspection();
        if let Err(error) = self.active.prompts.poll_context() {
            self.active.status = format!("Cannot resolve branch values. {error}");
        }
        self.poll_map()?;
        if let Some(r) = &mut self.active.review {
            // Keep the reviewed message stable while retries update the footer.
            let result = r.poll(&self.db);
            self.db.refresh_storage(&mut self.state);
            return result;
        }
        let before = std::mem::replace(&mut self.state, self.db.snapshot());
        if before.plugin.activation != self.state.plugin.activation
            || before.plugin.manifest.is_some() != self.state.plugin.manifest.is_some()
        {
            if self.plugins.open {
                self.list_plugins()?
            }
            if self.active.setup {
                self.refresh_prompts(false)?
            }
        }
        if self.state.returned
            && let Some(returned) = self.db.run(|h| Ok(h.returned()))?
        {
            self.restore(returned);
            self.state.returned = false;
        }
        if !self.state.busy()
            && let Some(child) = self.state.quest
        {
            let view = self.take_view(child)?;
            self.switch_to(view)?;
            return self.review(Action::Open(Target::Entry));
        }
        if before.reply != self.state.reply
            && let Some(id) = self.state.reply
        {
            self.refresh(id)?;
        }
        if before.status != self.state.status && !self.state.status.is_empty() {
            self.active.status.clone_from(&self.state.status);
        }
        if before.active != self.state.active
            || (before.unsaved_reply.is_some() && self.state.unsaved_reply.is_none())
            || before.replay != self.state.replay
            || before.checking_voice != self.state.checking_voice
        {
            self.active.status = if !self.state.status.is_empty() {
                self.state.status.clone()
            } else if self.state.checking_voice {
                "Testing the saved voice".into()
            } else if before.checking_voice {
                "Voice test ended".into()
            } else {
                String::new()
            };
            self.load()?;
        }
        if let Some(notice) = self.state.notice
            && before.notice != self.state.notice
        {
            self.active.status = notice.to_owned()
        }
        if let Some(pair) = self.active.deck.get(self.active.index)
            && self.state.presenting() == Some(pair.assistant)
        {
            self.active.card.deliver(
                self.state.replay.is_none().then_some(&self.state.completed),
                &self.state.caption,
            );
        }
        Ok(())
    }
    pub fn update(&mut self, input: Input) {
        if let Err(e) = self.handle(input) {
            self.active.status = e.to_string();
        }
    }
    fn handle(&mut self, input: Input) -> Result<()> {
        let result = self.apply(input);
        // The recording indicator and Cancel live on the stage. No path
        // to an editor, inspector or dialog may leave the mic hidden.
        if self.mic.is_some() && self.editing() {
            self.cancel_mic();
        }
        result
    }
    fn apply(&mut self, input: Input) -> Result<()> {
        use Input::*;
        match input {
            Section(page) => return self.open_page(page),
            ReturnToStage => return self.dismiss_workspace(),
            // Transport belongs to the experience. File work, search and
            // other open panels may take focus but never swallow it.
            Pause => {
                self.db.run(|h| h.pause())?;
                return self.poll();
            }
            Skip => {
                self.db.run(|h| h.skip())?;
                return self.poll();
            }
            _ => (),
        }
        if let Settings(control) = input {
            return self.settings(control);
        }
        if self.finding_setting() {
            match input {
                Stop => {
                    self.settings = None;
                    if !self.state.busy() {
                        return Ok(());
                    }
                }
                Plugin(plugins::Control::Off(_)) => (),
                _ => return Ok(()),
            }
        }
        if matches!(input, Undo | Redo | Reorder | Revision(_) | Setup | Save) {
            self.active.prompts.clear_selection();
        }
        // A result may never take selection back from a newer action.
        if matches!(
            input,
            Stop | NewCall
                | Switch
                | Setup
                | Files(_)
                | Navigate(_)
                | Review(_)
                | Query(_)
                | Page(_)
                | Swipe(_)
                | Send
                | Retry
                | Quick(_)
                | Plugin(_)
                | Sound(_)
                | Focus
        ) {
            self.forget_find();
        }
        #[cfg(feature = "media")]
        if matches!(input, Media(_)) && !matches!(input, Media(media::Control::HoverPlaylist(_))) {
            self.forget_find();
        }
        if matches!(
            input,
            CancelMic
                | Stop
                | Inspect
                | DeleteReply(_)
                | NewCall
                | Switch
                | Setup
                | Files(_)
                | Navigate(map::Action::Toggle)
                | Review(_)
                | Sound(sound::Control::Open | sound::Control::Forget)
        ) {
            self.cancel_mic();
        }
        if let Plugin(c) = input {
            return self.plugin_control(c);
        }
        if let Navigate(action) = input {
            return self.navigate(action);
        }
        if self.map.is_some() {
            if matches!(input, Stop) {
                self.map = None
            }
            return Ok(());
        }
        if self.plugins.open && !matches!(input, Stop) {
            return Ok(());
        }
        if matches!(input, Dictate) && !self.editing() {
            if let Some(mic) = &self.mic {
                mic.finish()
            } else {
                self.mic = Some(self.db.run(|h| h.dictate())?);
            }
            return self.poll();
        }
        if matches!(input, Send | Retry) && self.mic.is_some() {
            return Err(Error::Invalid("Finish or cancel dictation first"));
        }
        #[cfg(feature = "media")]
        if let Media(action) = input {
            if self.active.review.is_none() && !self.files.open && !self.files.running() {
                self.media_control(action)?;
            }
            return Ok(());
        }
        if let Files(action) = input {
            if (self.active.review.is_none()
                || matches!(action, files::Action::Close | files::Action::Cancel))
                && (!self.state.busy()
                    || matches!(
                        action,
                        // Local fields and list navigation may stay live.
                        // Loading or mutating a conversation still waits.
                        files::Action::Title(_)
                            | files::Action::Search(_)
                            | files::Action::Manage
                            | files::Action::Page(_)
                            | files::Action::Choose(crate::files::Kind::Attachment)
                            | files::Action::Drop(_)
                            | files::Action::Picture(_)
                            | files::Action::Clipboard(_)
                            | files::Action::Close
                            | files::Action::Remove(_)
                            | files::Action::Cancel
                    ))
            {
                return self.files(action);
            }
            return Ok(());
        }
        if self.files.running() {
            if matches!(input, Stop) {
                self.files.cancel();
            } else {
                return Ok(());
            }
            if !self.state.busy() {
                return Ok(());
            }
        }
        if self.files.open && !matches!(input, NewCall) {
            if matches!(input, Stop | Setup) {
                self.files = files::Files::default();
            }
            if !matches!(input, Stop) || self.state.active.is_none() {
                return Ok(());
            }
        }
        if let Sound(action) = input {
            return self.sound(action);
        }
        if let Review(action) = input {
            if !self.state.busy() {
                return self.review(action);
            }
            return Ok(());
        }
        if self.active.review.is_some() {
            if matches!(input, Stop) {
                return self.review(Action::Cancel);
            }
            return Ok(());
        }
        if matches!(
            input,
            Undo | Redo | Reorder | Complete | Send | Retry | Swipe(_) | Page(_) | Find(_)
        ) {
            self.active.preview = Default::default();
        }
        if matches!(input, Query(_) | Swipe(_) | Page(_) | Send | Retry) {
            self.clear_hit();
        }
        match input {
            Focus => self.chrome.hide(),
            Search => self.toggle_search(),
            ToggleHidden(id) if !self.editing() && !self.running() && self.shown() == Some(id) => {
                self.forget_find();
                let hidden = !self.active.card.hidden;
                self.db.run(move |h| {
                    h.check_reply_saved(id)?;
                    h.db.hide(id, hidden)
                })?;
                self.active.card.hidden = hidden;
                self.active.status = if hidden {
                    "Reply excluded from model context"
                } else {
                    "Reply included in model context"
                }
                .into();
            }
            DeleteReply(id) if !self.editing() && !self.running() && self.shown() == Some(id) => {
                self.forget_find();
                self.request_reply_delete(id)?;
                self.files.open = true;
            }
            Quick(op) => self.quick(op)?,
            Gesture(g) => self.placement.handle(g, self.state.motion, self.reduced),
            Style(change) => self.change_style(change)?,
            CaptionSize(s) => {
                self.size = s;
                self.persist_ui()?;
            }
            Motion(v) => {
                self.reduced = v;
                self.persist_ui()?;
            }
            #[cfg(test)]
            Compose(s) => self.set_composer(&s)?,
            Write(action) => self.change(action)?,
            Send => self.start(Source::Selected)?,
            Retry => {
                if let Some(p) = self.active.deck.get(self.active.index) {
                    self.start(Source::Retry(p.assistant))?
                }
            }
            Stop => {
                if let Some((turn, _)) = self.state.active {
                    self.db.cancel(turn, self.state.voice_epoch);
                }
                let expected = self.state.active;
                if let Some(draft) = self.db.run(move |h| h.stop(expected))? {
                    self.restore(draft);
                }
                self.poll()?;
                self.load()?;
            }
            Recall => {
                if let (Some((turn, _)), Some(token)) = (self.state.active, self.state.ticket) {
                    let draft = self.db.run(move |h| h.recall(turn, token))?;
                    self.restore(draft);
                    self.poll()?;
                } else if let Some((turn, _)) = self.state.active
                    && self.state.series.is_some()
                {
                    let call = self.active.call;
                    let draft = self.db.run(move |h| h.recall_guidance(call, turn))?;
                    self.restore(draft);
                    self.poll()?;
                }
            }
            HoldDialogue => {
                self.db.run(|h| h.hold_dialogue())?;
                self.poll()?;
            }
            Replay | CachedReplay(_) => {
                if let Some(&Pair { assistant, .. }) = self.active.deck.get(self.active.index) {
                    let cached = if let CachedReplay(expected) = input {
                        if expected != assistant {
                            return Err(Error::Invalid("Selected reply changed"));
                        }
                        true
                    } else {
                        false
                    };
                    self.db.run(move |h| h.toggle(assistant, cached))?;
                    self.poll()?;
                }
            }
            Inspect => {
                if let Some(&Pair { assistant, .. }) = self.active.deck.get(self.active.index) {
                    self.inspect(assistant)?;
                }
            }
            Page(delta) if !self.active.setup => {
                let index = self
                    .active
                    .index
                    .saturating_add_signed(delta)
                    .min(self.active.deck.len().saturating_sub(1));
                if delta == 0 && self.active.card.anchor.is_some() {
                    self.select_pair(index)?;
                } else if index != self.active.index {
                    let from = self.active.deck[self.active.index].assistant;
                    self.select_pair(index)?;
                    self.active.card.movement = Some(deck::Move {
                        from,
                        swipe: false,
                        forward: delta > 0,
                    });
                }
            }
            NewCall => {
                let current = self.active.call;
                let plan = self.db.run(move |h| {
                    Ok(h.db.setup(current)?.filter(|s| !s.retired).map(|s| s.plan))
                })?;
                let next = CallView::new(&self.db, self.profile.is_none(), plan)?;
                self.switch_to(next)?;
            }
            Switch if self.active.parent.is_none() => {
                let mut mains = self
                    .parked
                    .iter()
                    .filter(|(_, v)| v.parent.is_none())
                    .map(|(&id, _)| id);
                if let Some(id) = mains
                    .clone()
                    .find(|&id| id > self.active.call)
                    .or_else(|| mains.next())
                {
                    let to = self.db.run(move |h| h.db.enter(id))?;
                    let next = self.take_view(to)?;
                    self.switch_to(next)?;
                }
            }
            Query(s) => self.active.query = s,
            Find(direction) if !self.running() => self.find(direction)?,
            Swipe(delta) if !self.running() && self.active.card.alternatives.len() > 1 => {
                let i = (self.active.card.position as isize + delta)
                    .rem_euclid(self.active.card.alternatives.len() as isize);
                let id = self.active.card.alternatives[i as usize];
                let from = self.active.deck[self.active.index].assistant;
                self.db.select(self.active.call, id)?;
                self.refresh(id)?;
                self.active.card.movement = Some(deck::Move {
                    from,
                    swipe: true,
                    forward: delta > 0,
                });
            }
            Connection(action) => {
                self.connection(action)?;
                self.poll()?
            }
            Setup => {
                #[cfg(feature = "media")]
                {
                    self.media.open = false;
                }
                self.sound.open = false;
                if !self.active.setup {
                    self.connections.clear();
                    self.active.setup = true;
                    self.quick.open = false;
                    self.quick.vars.clear();
                    self.refresh_prompts(false)?;
                } else {
                    self.close_setup();
                    self.refresh_hints()?
                }
            }
            Prompt(action) => self.prompt(action)?,
            Prose(action) => self.prose_control(action)?,
            Endpoint(s) => self.active.endpoint = s,
            Model(s) => self.active.model = s,
            Script(_) | Local | Speak | Responses(_) => {
                let mut next = self.active.plan.clone();
                next.route.protocol = "chat".into();
                next.route.websocket = false;
                next.route.transport = Transport::Auto;
                if let Responses(transport) = input {
                    next.route.protocol = "responses".into();
                    next.route.transport = transport;
                    next.route.websocket = transport == Transport::Auto;
                }
                match input {
                    Script(b) => {
                        next.route.provider = "script".into();
                        next.route.model = if b { "B" } else { "A" }.into();
                        next.route.endpoint = "http://127.0.0.1/".parse().unwrap();
                    }
                    _ => {
                        next.route.provider = if matches!(input, Speak | Responses(_)) {
                            "loopback-speak"
                        } else {
                            "loopback"
                        }
                        .into();
                        next.route.endpoint = self
                            .active
                            .endpoint
                            .parse()
                            .map_err(|_| Error::Invalid("invalid loopback URL"))?;
                        if next.route.endpoint.scheme() != "http" {
                            return Err(Error::Invalid("use a loopback HTTP URL"));
                        }
                        next.route.model = self.active.model.trim().into();
                        next.route.check(true)?;
                    }
                }
                self.db.bind(self.active.call, &next)?;
                self.active.plan = next;
                self.refresh_fallback()?;
                self.poll()?;
                self.active.status = "Applied for next turn".into();
            }
            Edit(action) => {
                self.active.draft.edit(action);
                self.active.preview = Default::default();
            }
            Undo => self.active.draft.undo(),
            Redo => self.active.draft.redo(),
            Reorder => self.active.draft.reorder(),
            Complete => self.active.draft.complete("user"),
            Revision(delta) => {
                let preset = self.active.preset;
                let current = self.active.browsing.unwrap_or(self.active.plan.revision);
                let (id, mut prior) = self.db.run(move |h| {
                    let versions = h.db.revisions(preset)?;
                    let at = versions
                        .iter()
                        .position(|&id| id == current)
                        .ok_or(Error::Invalid("missing revision"))?;
                    let next = versions[at.saturating_add_signed(delta).min(versions.len() - 1)];
                    Ok((next, h.db.inspect(next)?))
                })?;
                prior.reserved_block = prior
                    .reserved_block
                    .max(self.active.draft.base().highest_block());
                self.active.draft.open(prior, None, None);
                self.active.browsing = Some(id);
                self.active.preview = Default::default();
                self.active.status =
                    format!("Revision {id} in draft. Save to restore as a new revision.");
            }
            Save => self.save_preset()?,
            Preview => self.preview(false)?,
            _ => {}
        }
        Ok(())
    }

    fn panel_status(&self) -> &str {
        self.state.storage_status().unwrap_or(&self.active.status)
    }

    pub fn view(&self) -> Element<'_, Input, Theme, Renderer> {
        if self.editing() {
            self.workspace()
        } else {
            self.stage()
        }
    }
}
