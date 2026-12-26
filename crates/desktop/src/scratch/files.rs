//! The only place a selected file becomes a transcript or attachment.
//! Review exports before saving a new copy. Long operations yield to Cancel.
use super::*;
use crate::files::{self, Kind as FileKind};
use iced_widget::column;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(Clone, Debug)]
pub enum Action {
    Open,
    Close,
    Title(String),
    Rename,
    Manage,
    Page(usize),
    Select(Id),
    Search(String),
    Find,
    Hit(Id),
    NextUser,
    Follow,
    Delete(bool),
    Confirm,
    Backup,
    Picture(usize),
    Clipboard(u32),
    Remove(usize),
    Choose(FileKind),
    Drop(PathBuf),
    Cancel,
    Prepare,
    Write(PathBuf),
}
enum Ready {
    Import(Import),
    Imported(Id, usize),
    Found(Vec<h_call::store::Hit>),
    Attachment(String, Vec<u8>),
    Picture(iced_wgpu::core::image::Handle, u32, u32),
    Save(PathBuf),
    Prepared(Export),
    Written,
}
struct Job {
    label: &'static str,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<Ready>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
#[derive(Default)]
pub(super) struct Files {
    pub open: bool,
    list: Vec<CallSummary>,
    name: String,
    query: String,
    hits: Vec<(Id, String)>,
    searched: bool,
    manage: bool,
    page: usize,
    confirm: Option<(Id, bool, String)>,
    export: Option<Export>,
    job: Option<Job>,
    pub picture: Option<(iced_wgpu::core::image::Handle, u32, u32)>,
}
impl Files {
    pub(super) fn preview(&mut self, data: Vec<u8>) -> Result<()> {
        self.run("Opening image…", move || {
            let (handle, w, h) = crate::picture::preview(&data)?;
            Ok(Ready::Picture(handle, w, h))
        })
    }
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
    pub fn cancel(&self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Release)
        }
    }
    fn run(
        &mut self,
        label: &'static str,
        f: impl FnOnce() -> Result<Ready> + Send + 'static,
    ) -> Result<()> {
        self.run_cancellable(label, move |_| f())
    }
    fn run_cancellable(
        &mut self,
        label: &'static str,
        f: impl FnOnce(Arc<AtomicBool>) -> Result<Ready> + Send + 'static,
    ) -> Result<()> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("local-files".into())
            .spawn(move || {
                let _ = tx.send(f(flag));
            })?;
        self.job = Some(Job { label, cancel, rx });
        Ok(())
    }
    pub(super) fn show_management(&mut self) {
        self.manage = true;
    }
    pub(super) fn modal(&self) -> bool {
        self.job.is_some()
            || self.picture.is_some()
            || self.confirm.is_some()
            || self.export.is_some()
    }
    pub(super) fn view<'a>(&'a self, app: &'a Scratch) -> Element<'a, Input, Theme, Renderer> {
        use self::Action::*;
        use Input::Files;
        use iced_wgpu::core::alignment::Vertical;
        use look::{ACCENT, DEEP, Icon, MUTED, button, glyph, heading, hint, text_input};
        if let Some((image, w, h)) = &self.picture {
            return column![
                row![
                    text(format!("Attachment   ·   {w} × {h}")).width(Fill),
                    button("Back").on_press(Files(Close))
                ],
                iced_widget::image(image.clone()).width(Fill).height(Fill)
            ]
            .spacing(12)
            .into();
        }
        if let Some(job) = &self.job {
            return container(
                column![heading(job.label), button("Cancel").on_press(Files(Cancel))].spacing(16),
            )
            .center(Fill)
            .into();
        }
        if let Some((_, whole, info)) = &self.confirm {
            return container(
                container(
                    column![
                        text(if *whole {
                            "Delete conversation?"
                        } else {
                            "Delete reply?"
                        })
                        .size(25)
                        .font(look::STRONG),
                        text(info).size(17),
                        row![
                            button("Cancel").on_press(Files(Cancel)),
                            button("Delete permanently")
                                .style(look::danger)
                                .on_press(Files(Confirm))
                        ]
                        .spacing(12)
                    ]
                    .spacing(22),
                )
                .max_width(510),
            )
            .center(Fill)
            .into();
        }
        if let Some(e) = &self.export {
            return container(container(column![
                text("Export selected branch").size(24).font(look::STRONG),
                text(format!("{} portable rows including {} return summaries. Includes compatible swipes.",e.rows,e.checkpoints)),
                text(format!("Left on this device   ·   {} hidden and {} other messages, {} mid-turn directions, {} attachments, {} actions, settings and plugin state.",e.hidden,e.omitted_messages,e.steers,e.attachments,e.actions)),
                text("The file contains private dialogue. Only share it with people you trust.").color(look::WARN),
                row![button("Cancel").on_press(Files(Cancel)),button("Save new JSONL…").style(look::primary).on_press(Files(Choose(FileKind::Export)))].spacing(12)
            ].spacing(20)).max_width(540)).center(Fill).into();
        }
        let v = &app.active;
        let ready = !app.running();
        let current = v.parent.unwrap_or(v.call);
        let can_rename = ready && !self.name.trim().is_empty() && self.name.trim() != v.title;
        let title = text_input("Conversation name", &self.name)
            .id("conversation-title")
            .on_input(|s| Files(Title(s)))
            .on_submit_maybe(can_rename.then_some(Files(Rename)));
        let new = button(
            row![
                glyph(Icon::Plus, 16., DEEP),
                text("New conversation").font(look::STRONG).size(14)
            ]
            .align_y(Vertical::Center)
            .spacing(8),
        )
        .style(look::primary)
        .on_press_maybe((ready && v.parent.is_none()).then_some(Input::NewCall));
        let current_row = column![
            row![
                look::eyebrow(if v.parent.is_some() {
                    "CURRENT SIDEQUEST"
                } else {
                    "CURRENT CONVERSATION"
                })
                .width(Fill),
                v.parent.is_none().then_some(new)
            ]
            .align_y(Vertical::Center),
            row![
                title,
                button("Rename").on_press_maybe(can_rename.then_some(Files(Rename))),
                button(if self.manage { "Less" } else { "Manage" }).on_press(Files(Manage))
            ]
            .spacing(8)
            .align_y(Vertical::Center)
        ]
        .spacing(10);
        let mut content = column![
            (!ready).then(
                || text("Finish playback or stop the turn to manage conversations.")
                    .size(14)
                    .color(look::WARN)
            ),
            current_row,
        ]
        .spacing(16);
        if self.manage {
            let pair = ready && !v.deck.is_empty();
            let mut options=column![
                heading("Files & backups"),
                row![
                    button("Import JSONL…").on_press_maybe(ready.then_some(Files(Choose(FileKind::Import)))),
                    button("Export branch…").on_press_maybe(pair.then_some(Files(Prepare))),
                    app.profile.is_some().then(||button("Back up now").on_press_maybe(ready.then_some(Files(Backup))))
                ].spacing(8).wrap(),
                hint("Import creates a conversation with no model connected. Your original file stays intact."),
            ].spacing(10);
            if let Some(p) = &app.profile {
                options = options.push(
                    text(format!(
                        "Local snapshots   ·   {}\n{}",
                        p.backups().display(),
                        app.backups.status
                    ))
                    .size(13)
                    .color(MUTED),
                )
            }
            options = options.push(
                row![
                    button("Follow to latest").on_press_maybe(pair.then_some(Files(Follow))),
                    button("Next user version").on_press_maybe(pair.then_some(Files(NextUser))),
                    button("Delete conversation…")
                        .style(look::danger)
                        .on_press_maybe(ready.then_some(Files(Delete(true))))
                ]
                .spacing(8)
                .wrap(),
            );
            content = content.push(look::section(options).id("files-backups"));
        }
        let lookup = ready && !self.query.trim().is_empty();
        let search = text_input("Filter titles or search messages", &self.query)
            .id("library-search")
            .on_input(|s| Files(Search(s)))
            .on_submit_maybe(lookup.then_some(Files(Find)));
        let term = self.query.trim().to_lowercase();
        content = content.push(
            row![
                search,
                (!term.is_empty()).then(|| button("Clear").on_press(Files(Search(String::new())))),
                button("Search messages").on_press_maybe(lookup.then_some(Files(Find)))
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
        let mut rows = column![].spacing(6);
        if self.searched {
            let title = match self.hits.len() {
                0 => "No messages found in main conversations",
                100 => "Top 100 matches   ·   Open a conversation to search its full history",
                _ => "Messages in main conversations",
            };
            rows = rows.push(hint(title));
            for (id, label) in &self.hits {
                rows = rows.push(
                    button(text(label).size(15))
                        .width(Fill)
                        .padding(12)
                        .on_press_maybe(ready.then_some(Files(Hit(*id)))),
                );
            }
        } else {
            const PAGE: usize = 40;
            let matches = self.list.iter().filter(|c| {
                c.parent.is_none() && (term.is_empty() || c.name.to_lowercase().contains(&term))
            });
            let total = matches.clone().count();
            let page = self.page.min(total.saturating_sub(1) / PAGE);
            if total == 0 {
                rows = rows.push(hint("No titles match. Try searching messages instead."));
            }
            if total > PAGE {
                rows = rows.push(
                    row![
                        text(format!(
                            "{}–{} of {total}",
                            page * PAGE + 1,
                            ((page + 1) * PAGE).min(total)
                        ))
                        .width(Fill)
                        .color(MUTED),
                        button("Previous").on_press_maybe(
                            (page > 0).then_some(Files(Page(page.saturating_sub(1))))
                        ),
                        button("Next").on_press_maybe(
                            ((page + 1) * PAGE < total).then_some(Files(Page(page + 1)))
                        )
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                )
            }
            for c in matches.skip(page * PAGE).take(PAGE) {
                let here = c.id == current;
                let color = if here { ACCENT } else { MUTED };
                let hint = if here {
                    "Return"
                } else if c.active.is_some() {
                    "Resume sidequest"
                } else {
                    "Open"
                };
                let card = row![
                    glyph(if here { Icon::Wave } else { Icon::Book }, 19., color),
                    column![
                        text(look::short(&c.name, 82)).size(16).font(look::STRONG),
                        text(format!(
                            "{} {}   ·   #{}",
                            c.count,
                            if c.count == 1 { "message" } else { "messages" },
                            c.id
                        ))
                        .size(13)
                        .color(MUTED)
                    ]
                    .spacing(4)
                    .width(Fill),
                    text(hint).size(14).color(color),
                    glyph(Icon::Right, 14., color)
                ]
                .spacing(12)
                .align_y(Vertical::Center);
                let action = if here {
                    Some(Input::ReturnToStage)
                } else {
                    ready.then_some(Files(Select(c.id)))
                };
                let mut item = button(card)
                    .padding([12, 16])
                    .width(Fill)
                    .on_press_maybe(action);
                if here {
                    item = item.style(look::selected);
                }
                rows = rows.push(item);
            }
        }
        content = content.push(rows);
        scrollable(content.padding(iced_wgpu::core::Padding {
            right: 14.,
            bottom: 18.,
            ..Default::default()
        }))
        .id("settings-panel")
        .height(Fill)
        .into()
    }
}
fn read(kind: FileKind, path: PathBuf, cancel: Arc<AtomicBool>) -> Result<Ready> {
    match kind {
        FileKind::Import => {
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
            {
                return Err(Error::Invalid("Choose a JSONL conversation file"));
            }
            let bytes = files::bytes(&path, 64 * 1024 * 1024)?;
            let text =
                std::str::from_utf8(&bytes).map_err(|_| Error::Invalid("Expected UTF-8 JSONL"))?;
            Import::parse(text, || cancel.load(Ordering::Acquire)).map(Ready::Import)
        }
        FileKind::Export => Ok(Ready::Save(path)),
        FileKind::Package => Err(Error::Invalid("Review native packages in Plugins")),
        #[cfg(feature = "media")]
        FileKind::Media => Err(Error::Invalid("Open local media in Player")),
        FileKind::Attachment => files::attachment(&path).map(|(m, b)| Ready::Attachment(m, b)),
    }
}
impl Scratch {
    fn activate(&mut self, id: Id) -> Result<()> {
        let to = self.db.run(move |h| h.db.enter(id))?;
        if to != self.active.call {
            let next = self.take_view(to)?;
            self.switch_to(next)?;
        }
        self.files = Files::default();
        Ok(())
    }
    pub(super) fn land(&mut self, id: Id) -> Result<()> {
        let call = self.active.call;
        self.db.select(call, id)?;
        self.active.deck = self.db.deck(call)?;
        self.active.index = profile::selected_index(&self.active.deck, Some(id));
        if self
            .active
            .deck
            .get(self.active.index)
            .is_some_and(|p| p.user == Some(id))
        {
            // A paired user search lands on its reply. A trailing input
            // or a skipped speaker has its own branch point.
            self.select_pair(self.active.index)
        } else {
            self.load()
        }
    }
    fn request_delete(&mut self, whole: bool) -> Result<()> {
        let call = self.active.call;
        if !whole {
            let pair = self
                .active
                .deck
                .get(self.active.index)
                .ok_or(Error::Invalid("Choose a reply"))?;
            return self.request_reply_delete(pair.assistant);
        }
        let children = self
            .files
            .list
            .iter()
            .filter(|r| r.parent == Some(call))
            .count();
        self.files.confirm = Some((
            call,
            true,
            format!(
                "Delete “{}” and its history including {children} sidequests? Local backups will remain.",
                self.active.title
            ),
        ));
        Ok(())
    }
    pub(super) fn request_reply_delete(&mut self, id: Id) -> Result<()> {
        let m = self.db.run(move |h| {
            h.check_reply_saved(id)?;
            h.db.message(id)
        })?;
        if m.conversation != self.active.call || m.role != Role::Assistant {
            return Err(Error::Invalid("Choose a reply in this conversation"));
        }
        let has_child = self.db.run(move |h| h.db.quest_at(id))?.is_some();
        let preview = m.text.chars().take(72).collect::<String>();
        self.files.confirm = Some((
            id,
            false,
            format!(
                "Delete reply {id} “{preview}”{}? If this is the last version, its paired user message is removed too. Later replies are kept.",
                if has_child {
                    " and its entire sidequest"
                } else {
                    ""
                }
            ),
        ));
        Ok(())
    }
    fn confirm_delete(&mut self) -> Result<()> {
        let (id, whole, _) = self
            .files
            .confirm
            .take()
            .ok_or(Error::Invalid("Confirm deletion first"))?;
        if whole {
            let parent = self.active.parent;
            if id != self.active.call {
                return Err(Error::Invalid("The selected conversation changed"));
            }
            // Stop the decks and seal any pending writes while their
            // conversation still exists. Never park a deleted draft.
            let next = self.db.run(move |h| {
                if h.snapshot_busy() {
                    return Err(Error::Invalid("Finish the turn before deleting"));
                }
                h.leave()?;
                if let Err(error) = h.db.delete_call(id, true) {
                    h.scope(id)?;
                    return Err(error);
                }
                match parent {
                    Some(p) => Ok(Some(p)),
                    None => h.db.resume_call(),
                }
            })?;
            self.reset_call_controls();
            self.parked
                .retain(|&key, v| key != id && v.parent != Some(id));
            self.active = match next {
                Some(to) => self.take_view(to)?,
                None => CallView::new(&self.db, self.profile.is_none(), None)?,
            };
            return self.load_call();
        } else {
            let call = self.active.call;
            let (child, selected, deck) = self.db.run(move |h| {
                h.check_reply_saved(id)?;
                let child = h.db.quest_at(id)?;
                h.db.delete(id, true)?;
                Ok((child, h.db.selected(call)?, h.db.deck(call)?))
            })?;
            if let Some(child) = child {
                self.parked.remove(&child);
            }
            self.active.deck = deck;
            self.active.index = self
                .active
                .deck
                .iter()
                .position(|p| Some(p.assistant) == selected)
                .unwrap_or(self.active.deck.len().saturating_sub(1));
        }
        self.files = Files::default();
        self.active.hit = None;
        self.load()
    }
    pub(super) fn poll_files(&mut self) -> Result<()> {
        let Some(job) = &self.files.job else {
            return Ok(());
        };
        let response = match job.rx.try_recv() {
            Ok(resp) => resp,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => Err(Error::Invalid("File worker stopped")),
        };
        let cancelled = job.cancel.load(Ordering::Acquire);
        self.files.job = None;
        let response = match response {
            Err(Error::Cancelled) => {
                self.active.status = "Cancelled".into();
                return Ok(());
            }
            other => other?,
        };
        if cancelled && !matches!(response, Ready::Imported(..) | Ready::Written) {
            self.active.status = "Cancelled".into();
            return Ok(());
        }
        match response {
            Ready::Import(data) => {
                let cancel = Arc::new(AtomicBool::new(false));
                let token = cancel.clone();
                let rx = self.db.request(move |h| {
                    let hidden = data.hidden_rows();
                    h.db.commit_import(data, || token.load(Ordering::Acquire))
                        .map(|id| Ready::Imported(id, hidden))
                })?;
                self.files.job = Some(Job {
                    label: "Importing conversation…",
                    cancel,
                    rx,
                });
            }
            Ready::Imported(id, hidden) => {
                self.activate(id)?;
                let report = if hidden == 0 {
                    String::new()
                } else {
                    format!(" {hidden} system or hidden rows kept out of context. ")
                };
                self.active.status =
                    format!("Imported.{report} Choose a model and review prompts before sending.");
            }
            Ready::Found(hits) => {
                self.files.searched = true;
                self.files.hits = hits
                    .into_iter()
                    .map(|h| {
                        (
                            h.id,
                            format!("#{}   ·   {}     {}", h.call, h.name, h.excerpt),
                        )
                    })
                    .collect();
                self.active.status = format!("{} matches", self.files.hits.len());
            }
            Ready::Prepared(report) => self.files.export = Some(report),
            Ready::Save(path) => self.files(Action::Write(path))?,
            Ready::Written => {
                self.files.export = None;
                self.active.status = "Saved a new JSONL file".into();
            }
            Ready::Picture(handle, w, h) => {
                self.files.open = true;
                self.files.picture = Some((handle, w, h));
            }
            Ready::Attachment(mime, data) => {
                let files = &mut self.active.files;
                if files.len() >= 8
                    || files.iter().map(|f| f.1.len()).sum::<usize>() + data.len()
                        > 32 * 1024 * 1024
                {
                    return Err(Error::Invalid("At most eight files and 32 MiB per draft"));
                }
                files.push((mime, data));
                self.active.preview = Default::default();
                self.files.open = false;
                self.active.status = "Attached for the next message".into();
            }
        }
        Ok(())
    }
    pub(super) fn files(&mut self, action: Action) -> Result<()> {
        use self::Action::*;
        if self.files.running() {
            if matches!(action, Cancel) {
                self.files.cancel()
            }
            return Ok(());
        }
        let call = self.active.call;
        match action {
            Cancel => {
                if self.files.list.is_empty() && self.files.confirm.is_some() {
                    self.files = Files::default();
                } else {
                    self.files.export = None;
                    self.files.confirm = None;
                }
            }
            Open => {
                self.files = Files {
                    open: true,
                    list: self.db.run(|h| h.db.calls())?,
                    name: self.active.title.clone(),
                    ..Default::default()
                };
                self.sound.open = false;
                self.close_setup();
            }
            Close => self.files = Files::default(),
            Backup => self.backups.start(true)?,
            Title(s) => self.files.name = s,
            Manage => self.files.manage = !self.files.manage,
            Page(i) => self.files.page = i,
            Rename => {
                let value = self.files.name.trim().to_owned();
                let title = value.clone();
                self.files.list = self.db.run(move |h| {
                    h.db.rename_call(call, &value)?;
                    h.db.calls()
                })?;
                self.active.title = title;
                self.active.status = "Conversation renamed".into();
            }
            Delete(whole) => self.request_delete(whole)?,
            Confirm => self.confirm_delete()?,
            Select(id) => self.activate(id)?,
            Follow => {
                let anchor = self
                    .active
                    .deck
                    .get(self.active.index)
                    .ok_or(Error::Invalid("Choose a reply"))?
                    .assistant;
                let tip = self.db.run(move |h| h.db.follow(anchor))?;
                self.land(tip)?;
                self.files.open = false;
            }
            NextUser => {
                let user = self
                    .active
                    .deck
                    .get(self.active.index)
                    .and_then(|p| p.user)
                    .ok_or(Error::Invalid("No user message"))?;
                let options = self.db.run(move |h| h.db.swipes(user))?;
                if options.len() < 2 {
                    return Err(Error::Invalid("No other user versions"));
                }
                let current = options.iter().position(|&v| v == user).unwrap();
                self.land(options[(current + 1) % options.len()])?;
                self.files.open = false;
            }
            Search(q) => {
                self.files.query = q;
                self.files.page = 0;
                self.files.searched = false;
                self.files.hits.clear();
            }
            Find => {
                let query = self.files.query.clone();
                let reader = self.db.run(|h| h.db.reader())?;
                self.files
                    .run_cancellable("Searching conversations…", move |cancel| {
                        reader.search(&query, None, cancel).map(Ready::Found)
                    })?;
            }
            Hit(id) => {
                let query = self.files.query.clone();
                let m = self.db.message(id)?;
                if m.conversation != call {
                    self.activate(m.conversation)?;
                }
                if self.active.call != m.conversation {
                    return Err(Error::Invalid(
                        "Pause the active sidequest to visit the parent match",
                    ));
                }
                self.chrome.search = true;
                self.active.query = query;
                self.active.hit = Some(id);
                self.land(id)?;
                self.files.open = false;
            }
            Prepare => {
                let reader = self.db.run(|h| h.db.reader())?;
                self.files
                    .run_cancellable("Checking the selected branch…", move |cancel| {
                        reader.export(call, cancel).map(Ready::Prepared)
                    })?;
            }
            Write(path) => {
                if !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
                {
                    return Err(Error::Invalid("Choose a new .jsonl filename"));
                }
                let data = self
                    .files
                    .export
                    .take()
                    .ok_or(Error::Invalid("Review the export first"))?
                    .jsonl;
                self.files.run("Writing a new file…", move || {
                    files::write_new(&path, data.as_bytes())?;
                    Ok(Ready::Written)
                })?;
            }
            Choose(kind) => self
                .files
                .run_cancellable("Choose a local file…", move |cancel| {
                    read(kind, files::choose(kind)?, cancel)
                })?,
            Drop(path) => {
                let kind = if path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
                {
                    FileKind::Import
                } else {
                    FileKind::Attachment
                };
                if kind == FileKind::Import && self.state.busy() {
                    return Err(Error::Invalid("Finish playback before importing"));
                }
                self.files
                    .run_cancellable("Reading file…", move |cancel| read(kind, path, cancel))?
            }
            Clipboard(seq) => self.files.run("Pasting picture…", move || {
                Ok(Ready::Attachment(
                    "image/png".into(),
                    crate::picture::pasted(seq)?,
                ))
            })?,
            Picture(i) => {
                let data = if let Some((_, data)) = self.active.files.get(i) {
                    data.clone()
                } else {
                    #[cfg(feature = "media")]
                    {
                        self.media
                            .attached
                            .as_ref()
                            .filter(|_| i == self.active.files.len())
                            .map(|a| a.2.clone())
                            .ok_or(Error::Invalid("Attachment changed"))?
                    }
                    #[cfg(not(feature = "media"))]
                    {
                        return Err(Error::Invalid("Attachment changed"));
                    }
                };
                self.files.preview(data)?
            }
            Remove(i) => {
                if i < self.active.files.len() {
                    let call = self.active.call;
                    self.db.run(move |h| h.db.remove_composer_file(call, i))?;
                    self.active.files.remove(i);
                    self.active.preview = Default::default();
                }
            }
        }
        Ok(())
    }
}

#[test]
fn transport_stays_live_while_a_file_is_loading_and_in_the_finder() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let reply = app.db.run(move |h| {
        h.db.append(
            call,
            Line {
                role: Role::Assistant,
                text: "Stay here a moment. No need to hurry.",
                name: "Fixture",
                speaker: None,
                stamp: 1,
            },
        )
    })?;
    app.refresh(reply)?;
    app.handle(Input::Replay)?;
    let (_sender, rx) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    app.files.job = Some(Job {
        label: "Opening image…",
        cancel: cancelled.clone(),
        rx,
    });
    app.handle(Input::Pause)?;
    assert!(app.state.paused);
    app.handle(Input::Skip)?;
    assert!(app.state.paused && !app.running());
    assert!(app.files.running() && !cancelled.load(Ordering::Acquire));
    app.files.job = None;
    app.handle(Input::Pause)?;
    app.handle(Input::Replay)?;
    app.handle(Input::Settings(settings::Control::Toggle))?;
    assert!(app.finding_setting() && app.running());
    app.escape();
    assert!(app.finding_setting() && !app.running());
    app.escape();
    assert!(!app.editing());
    Ok(())
}
