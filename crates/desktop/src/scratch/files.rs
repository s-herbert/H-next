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
    pub fn view(
        &self,
        call: Id,
        parent: Option<Id>,
        profile: Option<&crate::profile::Profile>,
    ) -> Element<'_, Input, Theme, Renderer> {
        use self::Action::*;
        use Input::Files;
        if let Some((image, w, h)) = &self.picture {
            return iced_widget::column![
                row![
                    text(format!("Attachment   ·   {w} × {h}")).width(Fill),
                    button("Back").on_press(Files(Close))
                ],
                iced_widget::image(image.clone()).width(Fill).height(Fill)
            ]
            .spacing(8)
            .into();
        }
        if let Some(job) = &self.job {
            return container(
                column![text(job.label), button("Cancel").on_press(Files(Cancel))].spacing(16),
            )
            .center_y(Fill)
            .into();
        }
        if let Some((_, _, info)) = &self.confirm {
            return container(
                column![
                    text(info).size(22),
                    row![
                        button("Keep").on_press(Files(Cancel)),
                        button("Delete permanently").on_press(Files(Confirm))
                    ]
                    .spacing(20)
                ]
                .spacing(24),
            )
            .center_y(Fill)
            .into();
        }
        if let Some(e) = &self.export {
            return container(column![
                text("Export selected branch").size(24),
                text(format!("{} portable rows including {} return summaries. Includes compatible swipes.",e.rows,e.checkpoints)),
                text(format!("Left on this device   ·   {} hidden and {} other messages, {} mid-turn directions, {} attachments, {} actions, settings and plugin state.",e.hidden,e.omitted_messages,e.steers,e.attachments,e.actions)),
                text("The saved file contains readable private dialogue. Only share it with people you trust."),
                row![button("Cancel").on_press(Files(Cancel)),button("Save new JSONL…").on_press(Files(Choose(FileKind::Export)))].spacing(20)
            ].spacing(20)).center_y(Fill).into();
        }
        let mut content = column![
            row![
                text("Conversations").width(Fill).size(24),
                button("Back").on_press(Files(Close))
            ]
            .spacing(12),
            row![
                text_input("Title", &self.name)
                    .on_input(|s| Files(Title(s)))
                    .on_submit(Files(Rename)),
                button("Rename").on_press(Files(Rename)),
                button("Delete call").on_press(Files(Delete(true)))
            ]
            .spacing(12),
            row![
                button("Follow to latest").on_press(Files(Follow)),
                button("Next user version").on_press(Files(NextUser)),
                button("Delete reply").on_press(Files(Delete(false))),
                button("Export branch").on_press(Files(Prepare))
            ]
            .spacing(12),
            row![
                button("Import JSONL…").on_press(Files(Choose(FileKind::Import))),
                text("Opens a new chat with no model connected. Your original file stays intact.")
            ]
            .spacing(16),
        ]
        .spacing(14);
        if let Some(p) = profile {
            content = content.push(
                row![
                    button("Back up now").on_press(Files(Backup)),
                    text(format!("Local snapshots   ·   {}", p.backups().display())).size(14)
                ]
                .spacing(14),
            )
        }
        content = content.push(
            row![
                text_input("Search across main conversations", &self.query)
                    .on_input(|s| Files(Search(s)))
                    .on_submit(Files(Find)),
                button("Find").on_press(Files(Find))
            ]
            .spacing(12),
        );
        if self.hits.len() == 100 {
            content = content.push(
                text("Showing the top 100 matches. Open a call to search its full list.").size(14),
            );
        }
        for (id, label) in &self.hits {
            content = content.push(button(text(label)).on_press(Files(Hit(*id))));
        }
        for c in self.list.iter().filter(|c| c.parent.is_none()) {
            let current = c.id == call || Some(c.id) == parent;
            let badge = if current {
                "Here"
            } else if c.active.is_some() {
                "Resume sidequest"
            } else {
                "Open"
            };
            content = content.push(
                row![
                    button(badge)
                        .on_press_maybe((!current).then_some(Files(Select(c.id))))
                        .width(170),
                    text(c.name.chars().take(80).collect::<String>()).width(Fill),
                    text(format!("{} messages", c.count)).size(14)
                ]
                .spacing(12),
            )
        }
        scrollable(content.padding(8)).height(Fill).into()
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
            return Err(Error::Invalid("Choose a reply in this call"));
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
                self.files.export = None;
                self.files.confirm = None;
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
            Rename => {
                let value = self.files.name.trim().to_owned();
                let title = value.clone();
                self.files.list = self.db.run(move |h| {
                    h.db.rename_call(call, &value)?;
                    h.db.calls()
                })?;
                self.active.title = title;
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
