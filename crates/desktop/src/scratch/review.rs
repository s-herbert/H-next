//! Edits and sidequest handoffs are staged locally until explicitly applied.
use super::*;
use crate::provider::{self, Packet, Worker};
use h_call::{
    chat::{Stream, Terminal},
    generation::{Opening, Settings},
};
use look::{MUTED, STRONG, button, text_input};

const ENTRY: &str = "Prepare a brief handoff from this conversation into the sidequest. Capture requests, mood, relevant facts and unresolved next steps. Keep the speaker's voice. Do not invent events.";
const RETURN: &str = "Write a first-person memory checkpoint in your own voice about the sidequest that just ended. Use at most two short paragraphs. Include the mood, length, what the user responded to, decisions and details worth carrying forward. Base it on the name alone if there was no dialogue.";

struct Pending {
    id: Id,
    worker: Worker,
    stream: Stream,
    settings: Settings,
}
struct Instructions {
    key: String,
    draft: Draft,
    default: &'static str,
    editing: bool,
    history: Option<Vec<SummaryReceipt>>,
}
impl Instructions {
    fn new(db: &Host, preset: Id, target: Target) -> Result<Option<Self>> {
        let (label, default) = match target {
            Target::Entry => ("entry", ENTRY),
            Target::Return => ("return", RETURN),
            _ => return Ok(None),
        };
        let key = format!("summary/{preset}/{label}");
        let read = key.clone();
        let saved = db.run(move |h| h.db.preference::<String>(&read))?;
        Ok(Some(Self {
            key,
            draft: Draft::new(saved.as_deref().unwrap_or(default)),
            default,
            editing: false,
            history: None,
        }))
    }
    fn view(&self) -> Option<Element<'_, Input, Theme, Renderer>> {
        use Action::*;
        if let Some(receipts) = &self.history {
            let mut rows = iced_widget::column![].spacing(12);
            if receipts.is_empty() {
                rows = rows.push(text("No summary requests here."));
            }
            for item in receipts {
                let billed = item
                    .charge
                    .map_or_else(|| "unknown".into(), |v| format!("{v:?}"));
                let usage = item
                    .usage
                    .as_ref()
                    .map_or_else(|| "unknown".into(), ToString::to_string);
                rows=rows.push(text(format!(
                    "#{}   {}   {}   ·   preset revision {}\nRequested   {} / {}    ·    Reported   {} / {}\nUsage   {}    ·    Cost   {}",
                    item.id,item.direction,item.state,item.revision,item.route.provider,item.route.model,
                    item.provider.as_deref().unwrap_or("unknown"),item.model.as_deref().unwrap_or("unknown"),usage,billed
                )).size(15));
            }
            let older = receipts
                .last()
                .filter(|_| receipts.len() == 25)
                .map(|r| Input::Review(History(Some(r.id))));
            return Some(
                iced_widget::column![
                    text("Summary requests in this conversation")
                        .font(STRONG)
                        .size(22),
                    scrollable(rows).height(Fill),
                    row![
                        button("Back").on_press(Input::Review(Cancel)),
                        button("Newest").on_press(Input::Review(History(None))),
                        button("Older").on_press_maybe(older)
                    ]
                    .spacing(8)
                ]
                .height(Fill)
                .spacing(10)
                .into(),
            );
        }
        if !self.editing {
            return None;
        }
        Some(iced_widget::column![
            text("Summary instructions").font(STRONG).size(22),
            text("These instructions guide summary generation for every conversation and model using this preset.").size(15).color(MUTED),
            text_editor(&self.draft.content).height(Fill).style(look::editor).padding(14)
                .on_action(|a|Input::Review(Edit(a)))
                .key_binding(|k| crate::editor::key(k,Input::Review(Undo),Input::Review(Redo))),
            row![
                button("Back to draft").on_press(Input::Review(Cancel)),
                button("Save for preset").style(look::primary).on_press(Input::Review(SavePrompt)),
                button("Reset to default").on_press(Input::Review(ResetPrompt))
            ].spacing(8).wrap()
        ].height(Fill).spacing(10).into())
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Target {
    User,
    Reply,
    Entry,
    Return,
}

#[derive(Debug, Clone)]
pub enum Action {
    Open(Target),
    Name(String),
    Phases(String),
    Total(String),
    Edit(text_editor::Action),
    Undo,
    Redo,
    Cancel,
    Save,
    Resend,
    Include(bool),
    Inspect(Id),
    Hide,
    Full,
    Generate,
    Prompt,
    SavePrompt,
    ResetPrompt,
    History(Option<Id>),
    PauseQuest,
}
pub(super) struct Review {
    target: Target,
    name: String,
    phases: String,
    total: String,
    id: Id,
    draft: Draft,
    hidden: bool,
    attachments: Vec<(Id, String, u32)>,
    include: bool,
    full: bool,
    instructions: Option<Instructions>,
    pending: Option<Pending>,
}
impl Review {
    pub fn running(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn preview(&self) -> Option<&str> {
        let job = self.pending.as_ref()?;
        let draft = job.stream.partial();
        Some(
            if !draft.is_empty() && job.settings.opening(draft) == Opening::Clear {
                draft
            } else {
                "Waiting for the model…"
            },
        )
    }
    fn back(&mut self, db: &Host) -> Result<bool> {
        if let Some(mut run) = self.pending.take() {
            run.worker.cancel_into(&mut run.stream);
            let receipt = PendingSummary::new(run.id, &run.stream.abort(true));
            db.run(move |h| h.finish_summary(receipt))?;
            return Ok(true);
        }
        if let Some(form) = self.instructions.as_mut() {
            if form.history.take().is_some() {
                return Ok(true);
            }
            if std::mem::take(&mut form.editing) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn poll(&mut self, db: &Host) -> Result<()> {
        use tokio::sync::mpsc::error::TryRecvError;
        let Some(Pending {
            worker,
            stream,
            id,
            settings,
        }) = &mut self.pending
        else {
            return Ok(());
        };
        for _ in 0..32 {
            let result = match worker.rx.try_recv() {
                Ok(Packet::Bytes(bytes)) => {
                    stream.feed(&bytes);
                    continue;
                }
                Ok(Packet::Frame(data)) => {
                    stream.response_frame(&data);
                    continue;
                }
                Ok(Packet::Done) => std::mem::take(stream).finish(|_, _| false),
                Ok(Packet::Json(data)) => provider::complete(&worker.protocol, &data, |_, _| false),
                Ok(Packet::Rejected(_, reply)) => *reply,
                Ok(Packet::TimedOut) => std::mem::take(stream).timed_out(),
                Err(TryRecvError::Empty) => break,
                _ => std::mem::take(stream).abort(false),
            };
            let result = if settings.opening(result.text()) == Opening::Reject {
                result.reject()
            } else {
                result
            };
            let receipt = PendingSummary::new(*id, &result);
            self.pending = None;
            db.run(move |h| h.finish_summary(receipt))?;
            if result.terminal() != Terminal::Complete || result.text().trim().is_empty() {
                return Err(Error::Invalid(
                    "Summary failed. The existing draft is unchanged.",
                ));
            }
            self.draft.set_text(result.text());
            break;
        }
        Ok(())
    }
    pub fn view(&self, child: bool, model: Option<&str>) -> Element<'_, Input, Theme, Renderer> {
        use Action::*;
        let (title, details) = match self.target {
            Target::User => (
                "Edit your message",
                "Save here or resend your edit on a new branch.",
            ),
            Target::Reply => ("Edit reply", "Saving replaces the text of this reply."),
            Target::Entry if self.full => (
                "Sidequest context",
                "Full history is in use. Choose a summary to replace it with just the text below.",
            ),
            Target::Entry => (
                if child {
                    "Sidequest context"
                } else {
                    "Start a sidequest"
                },
                "Give this sidequest a summary of what came before, or bring the full parent history.",
            ),
            Target::Return => (
                "Return to parent",
                "Review what to carry back. Saving ends this sidequest and adds the summary to its parent.",
            ),
        };
        if let Some(form) = &self.instructions
            && let Some(view) = form.view()
        {
            return view;
        }
        if let Some(partial) = self.preview() {
            return iced_widget::column![
                text("Generating a draft…").font(STRONG).size(22),
                scrollable(text(partial)).height(Fill),
                button("Stop and keep previous draft").on_press(Input::Review(Cancel))
            ]
            .spacing(10)
            .height(Fill)
            .into();
        }
        let mut controls = row![button("Cancel").on_press(Input::Review(Cancel))].spacing(10);
        {
            let save = match self.target {
                Target::Return => "End and save",
                Target::Entry if !child => "Enter with summary",
                Target::Entry => "Use summary",
                _ => "Save in place",
            };
            controls = controls.push(
                button(save)
                    .style(look::primary)
                    .on_press(Input::Review(Save)),
            );
            if matches!(self.target, Target::Entry | Target::Return) {
                if matches!(self.target, Target::Entry) {
                    controls = controls.push(
                        button(if self.full {
                            "Keep full history"
                        } else {
                            "Use full history"
                        })
                        .on_press(Input::Review(Full)),
                    );
                }
                controls = controls
                    .push(
                        button(text(format!(
                            "Generate with {}",
                            look::short(model.unwrap_or("selected model"), 24)
                        )))
                        .on_press_maybe(model.map(|_| Input::Review(Generate))),
                    )
                    .push(button("Instructions").on_press(Input::Review(Prompt)))
                    .push(button("Requests").on_press(Input::Review(History(None))));
            } else {
                controls = controls.push(look::tooltip(
                    button(if self.hidden {
                        "Include in context"
                    } else {
                        "Hide from context"
                    })
                    .on_press(Input::Review(Hide)),
                    "Change model context and close without saving text edits",
                    true,
                ));
                if matches!(self.target, Target::User) {
                    controls =
                        controls.push(button("Resend as branch").on_press(Input::Review(Resend)));
                }
            }
        }
        let editor = text_editor(&self.draft.content)
            .id("review-editor")
            .padding(15)
            .style(look::editor)
            .size(17)
            .placeholder(if matches!(self.target, Target::Entry | Target::Return) {
                "Write a summary or generate a draft to review…"
            } else {
                ""
            })
            .height(Fill)
            .on_action(|a| Input::Review(Edit(a)))
            .key_binding(|key| crate::editor::key(key, Input::Review(Undo), Input::Review(Redo)));
        let plan = matches!(self.target, Target::Entry).then(|| {
            row![
                iced_widget::column![
                    look::hint("Sidequest name"),
                    text_input("Name", &self.name).on_input(|s| Input::Review(Name(s)))
                ]
                .spacing(5),
                iced_widget::column![
                    look::hint("Phases"),
                    text_input("Optional", &self.phases).on_input(|s| Input::Review(Phases(s)))
                ]
                .spacing(5)
                .width(128),
                iced_widget::column![
                    look::hint("Messages"),
                    text_input("Optional", &self.total).on_input(|s| Input::Review(Total(s)))
                ]
                .spacing(5)
                .width(128),
            ]
            .spacing(8)
        });
        let attached = (!self.attachments.is_empty()).then(|| {
            let mut items = row![].spacing(6);
            for (id, mime, size) in &self.attachments {
                items = items.push(
                    button(text(format!("{mime}  {}K", size.div_ceil(1024))).size(13))
                        .on_press_maybe(
                            mime.starts_with("image/")
                                .then_some(Input::Review(Inspect(*id))),
                        ),
                );
            }
            iced_widget::column![
                items.wrap(),
                matches!(self.target, Target::User).then(|| iced_widget::checkbox(self.include)
                    .label("Include these files when resending as a branch")
                    .on_toggle(|v| Input::Review(Include(v))))
            ]
            .spacing(5)
        });
        iced_widget::column![
            iced_widget::column![
                text(title).font(STRONG).size(23),
                text(details).size(14).color(MUTED)
            ]
            .spacing(5),
            plan,
            attached,
            editor,
            controls.wrap()
        ]
        .spacing(12)
        .height(Fill)
        .into()
    }
}

impl Scratch {
    fn return_to_parent(&mut self, summary: Option<String>) -> Result<()> {
        let child = self.active.call;
        let parent = self.active.parent.ok_or(Error::Invalid("No parent"))?;
        let state = if summary.is_some() {
            QuestState::Ended
        } else {
            QuestState::Paused
        };
        let next = self.take_view(parent)?;
        self.switch_with(next, move |db| {
            db.transition(child, state, summary.as_deref())
        })
    }
    fn open_review(&mut self, target: Target) -> Result<()> {
        let view = &self.active;
        let pair = view.deck.get(view.index);
        let child = view.parent.is_some();
        let call = view.call;
        let (id, text, hidden, full) = match target {
            Target::Entry if child => {
                let entry = self.db.run(move |h| h.db.entry(call))?;
                (
                    call,
                    entry.summary.unwrap_or_default(),
                    false,
                    entry.mode == Inheritance::Full,
                )
            }
            Target::Entry => {
                let anchor = pair.ok_or(Error::Invalid("Choose a reply"))?.assistant;
                if let Some(id) = self.db.run(move |h| h.db.quest_at(anchor))? {
                    let next = self.take_view(id)?;
                    return self
                        .switch_with(next, move |db| db.transition(id, QuestState::Active, None));
                }
                (anchor, String::new(), false, false)
            }
            Target::Return => (
                call,
                self.db
                    .run(move |h| h.db.return_summary(call))?
                    .unwrap_or_default(),
                false,
                false,
            ),
            Target::User | Target::Reply => {
                let id = if matches!(target, Target::User) {
                    view.card
                        .input(pair)
                        .ok_or(Error::Invalid("No user message"))?
                } else {
                    pair.ok_or(Error::Invalid("Choose a reply"))?.assistant
                };
                let m = self.db.run(move |h| {
                    h.check_reply_saved(id)?;
                    h.db.message(id)
                })?;
                (id, m.text, m.hidden, false)
            }
        };
        let q = if child {
            self.db.run(move |h| h.db.quest(call))?
        } else {
            None
        };
        let (name, plan) = q.map_or_else(
            || ("Sidequest".to_owned(), QuestPlan::default()),
            |q| (q.name, q.plan),
        );
        let show = |v: Option<u32>| v.map(|i| i.to_string()).unwrap_or_default();
        let attachments = if matches!(target, Target::User | Target::Reply) {
            self.db.run(move |h| h.db.attachment_info(call, id))?
        } else {
            vec![]
        };
        let instructions = Instructions::new(&self.db, view.preset, target)?;
        self.active.review = Some(Review {
            instructions,
            attachments,
            include: true,
            name,
            phases: show(plan.phases),
            total: show(plan.total),
            target,
            id,
            draft: Draft::new(&text),
            hidden,
            full,
            pending: None,
        });
        self.active.status.clear();
        Ok(())
    }
    fn apply_entry(&mut self, id: Id, summary: String, full: bool) -> Result<()> {
        let new = self.active.parent.is_none();
        if !full && summary.trim().is_empty() {
            return Err(Error::Invalid("Enter a summary or use full history"));
        }
        let r = self
            .active
            .review
            .as_ref()
            .ok_or(Error::Invalid("Missing sidequest review"))?;
        let count = |s: &str| {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                s.trim()
                    .parse::<u32>()
                    .map(Some)
                    .map_err(|_| Error::Invalid("Use a positive whole number or leave it empty"))
            }
        };
        let name = r.name.trim().to_owned();
        let plan = QuestPlan {
            phases: count(&r.phases)?,
            total: count(&r.total)?,
        };
        let title = name.clone();
        let target = if new {
            EntryTarget::Launch {
                parent: self.active.call,
                anchor: id,
            }
        } else {
            EntryTarget::Child(id)
        };
        plan.validate(&name)?;
        let commit = move |db: &mut Store| {
            db.commit_entry(target, &name, plan, (!full).then_some(summary.as_str()))
        };
        if new {
            let (saved, child) = self.prepare_switch(commit)?;
            // The new anchor now exists even if the initial read fails.
            // Re-entering it must not create a second child.
            self.active.review = None;
            let view = self.take_view(child)?;
            self.install_view(view, saved)?;
        } else {
            self.db.run(move |h| commit(&mut h.db))?;
            self.active.review = None;
            self.active.title = title;
        }
        Ok(())
    }
    pub(super) fn review(&mut self, action: Action) -> Result<()> {
        use Action::*;
        match action {
            Open(t) => return self.open_review(t),
            PauseQuest => return self.return_to_parent(None),
            Cancel => {
                if let Some(r) = &mut self.active.review
                    && r.back(&self.db)?
                {
                    self.db.refresh_storage(&mut self.state);
                    return Ok(());
                }
                self.active.review = None;
                return Ok(());
            }
            _ => (),
        }
        let Some(r) = self.active.review.as_mut() else {
            return Ok(());
        };
        if r.running() {
            return Ok(());
        }
        let id = r.id;
        let target = r.target;
        let call = self.active.call;
        if let Some(form) = &mut r.instructions {
            if form.editing {
                match action {
                    Edit(a) => form.draft.edit(a),
                    Undo => form.draft.undo(),
                    Redo => form.draft.redo(),
                    SavePrompt => {
                        let key = form.key.clone();
                        let value = form.draft.text();
                        if value.trim().is_empty() || value.len() > 65536 {
                            return Err(Error::Invalid("Enter instructions up to 64 KiB"));
                        }
                        self.db.run(move |h| h.db.prefer(&key, &value))?;
                        form.editing = false;
                        self.active.status = "Saved for this preset".into();
                    }
                    ResetPrompt => form.draft.set_text(form.default),
                    _ => (),
                }
                return Ok(());
            }
            if let History(before) = action {
                form.history = Some(self.db.run(move |h| h.db.summary_receipts(call, before))?);
                return Ok(());
            }
            if form.history.is_some() {
                return Ok(());
            }
            if matches!(action, Prompt) {
                form.editing = true;
                return Ok(());
            }
        }
        match action {
            Include(v) => {
                r.include = v;
                return Ok(());
            }
            Inspect(blob) => {
                if !r.attachments.iter().any(|(b, _, _)| *b == blob) {
                    return Err(Error::Invalid("Attachment unavailable"));
                }
                let data = self
                    .db
                    .run(move |h| h.db.read_attached_image(call, id, blob))?;
                return self.files.preview(data);
            }
            Name(s) => {
                r.name = s;
                return Ok(());
            }
            Phases(s) => {
                r.phases = s;
                return Ok(());
            }
            Total(s) => {
                r.total = s;
                return Ok(());
            }
            Undo => {
                r.draft.undo();
                return Ok(());
            }
            Redo => {
                r.draft.redo();
                return Ok(());
            }
            Edit(a) => {
                r.draft.edit(a);
                return Ok(());
            }
            Hide => {
                let hidden = !r.hidden;
                self.db.run(move |h| h.db.hide(id, hidden))?;
            }
            Generate => {
                let plan = self.active.plan.clone();
                let source = match target {
                    Target::Return => SummarySource::Return,
                    Target::Entry if self.active.parent.is_some() => SummarySource::Entry,
                    Target::Entry => SummarySource::Launch(id),
                    _ => return Err(Error::Invalid("No summary here")),
                };
                let instructions = r
                    .instructions
                    .as_ref()
                    .ok_or(Error::Invalid("No summary instructions"))?
                    .draft
                    .text();
                let name = r.name.clone();
                let (id, worker, settings) = self
                    .db
                    .run(move |h| h.summary(call, &plan, source, &instructions, &name))?;
                self.active.status.clear();
                let stream = provider::decoder(&worker.protocol);
                r.pending = Some(Pending {
                    id,
                    worker,
                    stream,
                    settings,
                });
                return Ok(());
            }
            Save | Full | Resend => {
                let text = r.draft.content.text();
                match target {
                    Target::Entry => return self.apply_entry(id, text, matches!(action, Full)),
                    Target::Return => {
                        if text.trim().is_empty() {
                            return Err(Error::Invalid(
                                "Enter a reviewed summary or pause the sidequest",
                            ));
                        }
                        return self.return_to_parent(Some(text));
                    }
                    Target::User if matches!(action, Resend) => {
                        let include = r.include;
                        self.state = self.db.run(move |h| h.resend(call, id, &text, include))?;
                        self.active.review = None;
                        return self.refresh(self.state.reply.unwrap());
                    }
                    _ => self.db.run(move |h| {
                        h.check_reply_saved(id)?;
                        h.db.edit(id, &text)
                    })?,
                }
            }
            _ => (),
        }
        self.active.review = None;
        self.load()
    }
}
