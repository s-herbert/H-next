//! A manual local player. Opening a playlist never grants a model access
//! to the filesystem. The user can attach a frame or permit one inspection.
use super::{Element, Fill, Input, Renderer, Scratch, Theme, files, look};
use crate::{
    files as local,
    player::{Command, LABELS, format_time},
};
use h_call::{
    media::{DECKS, MAX_FILES, Repeat},
    store::{Error, Result},
};
use h_stage::{Frame, decode};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

mod controls;
mod listening;
mod scrub;
mod settings;

const VIDEO: usize = 0;
const LISTENING: usize = 1;
type MediaElement<'a> = Element<'a, Input, Theme, Renderer>;

#[derive(Clone, Debug)]
pub enum Control {
    Panel,
    OpenPlayer(usize),
    Tab(usize),
    Choose(bool),
    Drop(PathBuf),
    Load,
    Discard,
    Apply(Command),
    At(usize, Command),
    Scrub(usize, Command),
    Release(usize),
    CancelDrag,
    Playlist,
    PlaylistScroll(usize),
    HoverPlaylist(bool),
    Listening(std::sync::Arc<[String]>, usize, Command),
    Remaining(usize),
    Capture,
    Grant,
    Revoke,
    Unshare,
    Cinema,
}
struct List {
    files: Vec<PathBuf>,
    ignored: usize,
    replace: bool,
}
enum Ready {
    Playlist(List),
    File(PathBuf, bool),
    Capture(u64, i64, Vec<u8>),
}
#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub cinema: bool,
    pub attached: Option<(u64, i64, Vec<u8>)>,
    submitted: Option<(u64, Frame)>,
    slot: usize,
    scrubbing: Option<scrub::Drag>,
    playlist: bool,
    hovering: bool,
    playlist_scroll: usize,
    remaining: [bool; DECKS],
    list: Option<List>,
    pending: Option<mpsc::Receiver<Result<Ready>>>,
}
impl Panel {
    pub(super) fn retain_presented(&self, view: &mut crate::player::View) {
        // A pause or a downward correction of a display estimate cannot
        // rewind this generation. A seek or a new item changes epoch.
        if let Some((epoch, shown)) = &self.submitted
            && *epoch == view.epoch
            && view
                .picture
                .as_ref()
                .is_some_and(|v| v.pts_us < shown.pts_us)
        {
            view.picture = Some(shown.clone());
        }
    }
}
fn playlist(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("m3u") || ext.eq_ignore_ascii_case("m3u8"))
}
fn read(path: PathBuf, replace: bool) -> Result<Ready> {
    local::check_local(&path)?;
    if !playlist(&path) {
        return Ok(Ready::File(path, replace));
    }
    let bytes = local::bytes(&path, 2 * 1024 * 1024)?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| Error::Invalid("Expected a UTF-8 playlist"))?;
    let base = path
        .parent()
        .ok_or(Error::Invalid("Missing playlist directory"))?;
    let mut list = List {
        files: vec![],
        ignored: 0,
        replace,
    };
    for item in text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        if list.files.len() >= MAX_FILES {
            return Err(Error::Invalid("Playlist exceeds 1024 items"));
        }
        let candidate = base.join(item);
        if item.contains("://")
            || decode::supported(&candidate).is_none()
            || local::check_local(&candidate).is_err()
        {
            list.ignored += 1;
        } else {
            list.files.push(candidate)
        }
    }
    if list.files.is_empty() {
        return Err(Error::Invalid("No supported local files in playlist"));
    }
    Ok(Ready::Playlist(list))
}
impl Panel {
    pub(super) fn reconfigure(&mut self, enabled: crate::player::Enabled) {
        if !enabled.slot(self.slot) {
            self.pending = None;
            self.list = None;
            self.slot = if enabled.video { VIDEO } else { LISTENING };
        }
        self.scrubbing = None;
        if !enabled.audio {
            self.close_playlist();
        }
        if !enabled.video {
            self.cinema = false;
            self.attached = None;
            self.submitted = None;
        }
    }
    fn close_playlist(&mut self) {
        self.playlist = false;
        self.hovering = false;
        self.playlist_scroll = 0;
    }
    pub(super) fn working(&self) -> bool {
        self.pending.is_some()
    }
    fn request(&mut self, op: impl FnOnce() -> Result<Ready> + Send + 'static) -> Result<()> {
        if self.working() {
            return Err(Error::Invalid("A media selection is pending"));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("media-selection".into())
            .spawn(move || {
                let _ = tx.send(op());
            })?;
        self.pending = Some(rx);
        Ok(())
    }
}
impl Scratch {
    pub(crate) fn playlist_open(&self) -> bool {
        (self.media.playlist || self.media.hovering)
            && !self.state.media.decks[LISTENING].labels.is_empty()
    }
    pub(crate) fn close_playlist(&mut self) {
        self.media.close_playlist();
    }
    pub(crate) fn cancel_media_drag(&mut self) {
        self.media.scrubbing = None;
    }
    pub(crate) fn dropped(&mut self, path: PathBuf) {
        if (self.media.open || !self.editing())
            && (decode::supported(&path).is_some() || playlist(&path))
        {
            self.update(Input::Media(Control::Drop(path)))
        } else {
            self.update(Input::Files(files::Action::Drop(path)))
        }
    }
    pub(crate) fn submitted(&mut self) {
        let preview = self.media.open
            && self.media.slot == VIDEO
            && self.media.list.is_none()
            && !self.finding_setting()
            && self.workspace_page() == Some(super::settings::Page::Player);
        if preview || !self.editing() {
            let m = &self.state.media;
            self.media.submitted = m.picture.clone().map(|p| (m.epoch, p));
        } else {
            self.media.submitted = None
        }
        self.db
            .displayed
            .update(self.active.call, self.media.submitted.clone())
    }
    fn send_media(&mut self, slot: usize, cmd: Command) -> Result<()> {
        self.send_media_if(slot, |_| true, cmd)
    }
    fn send_media_if(
        &mut self,
        slot: usize,
        current: impl FnOnce(&crate::player::View) -> bool + Send + 'static,
        cmd: Command,
    ) -> Result<()> {
        let call = self.active.call;
        self.cancel_media_drag();
        // Check the gesture and act in the same controller job. A tick
        // or a tool can change the source after the last desktop frame.
        self.db.run(move |h| {
            if current(h.media_view()) {
                h.media(call, slot, cmd)?;
            }
            Ok(())
        })?;
        let live = self.db.snapshot();
        self.state.media = live.media;
        self.state.ongoing = live.ongoing;
        if self.state.media.decks[LISTENING].labels.is_empty() {
            self.close_playlist();
        }
        Ok(())
    }
    pub(super) fn media_control(&mut self, c: Control) -> Result<()> {
        use Control::*;
        let p = &mut self.media;
        match c {
            Panel => {
                let enabled = self.state.media.enabled;
                if !enabled.slot(p.slot) {
                    p.slot = (0..DECKS)
                        .find(|&i| enabled.slot(i))
                        .ok_or(Error::Invalid("Enable a player in Plugins"))?;
                }
                p.open = !p.open;
                p.close_playlist();
                p.scrubbing = None;
                p.list = None;
                p.pending = None;
                self.close_setup();
                self.sound.open = false;
                self.cancel_mic();
            }
            OpenPlayer(slot) => {
                self.open_page(super::settings::Page::Player)?;
                self.media_control(Tab(slot))?;
            }
            Tab(slot) if self.state.media.enabled.slot(slot) && !p.working() => {
                p.slot = slot;
                p.scrubbing = None;
            }
            Tab(_) => {}
            Choose(replace) => {
                p.request(move || read(local::choose(local::Kind::Media)?, replace))?
            }
            Drop(path) => {
                if !p.open {
                    p.close_playlist();
                    p.slot = if decode::supported(&path) == Some(decode::Kind::Video) {
                        VIDEO
                    } else {
                        LISTENING
                    };
                }
                if !self.state.media.enabled.slot(p.slot) {
                    return Err(Error::Invalid("Enable this player in Plugins"));
                }
                if playlist(&path) {
                    p.open = true;
                    p.request(move || read(path, false))?
                } else {
                    self.send_media(self.media.slot, Command::Load(vec![path], false))?;
                }
            }
            Load => {
                let list = p
                    .list
                    .take()
                    .ok_or(Error::Invalid("Review a playlist first"))?;
                self.send_media(self.media.slot, Command::Load(list.files, list.replace))?;
            }
            Apply(cmd) => self.send_media(self.media.slot, cmd)?,
            At(slot, cmd) => self.send_media(slot, cmd)?,
            Discard => {
                p.list = None;
                p.pending = None;
            }
            Playlist => {
                p.playlist = !p.playlist;
                p.hovering = false;
                p.playlist_scroll = 0;
            }
            HoverPlaylist(hovering) => {
                p.hovering = hovering;
                if !p.playlist && !hovering {
                    p.playlist_scroll = 0;
                }
            }
            Listening(labels, index, cmd) => self.send_media_if(
                LISTENING,
                move |view| {
                    let live = &view.decks[LISTENING];
                    std::sync::Arc::ptr_eq(&labels, &live.labels) && live.index == index
                },
                cmd,
            )?,
            PlaylistScroll(offset) => p.playlist_scroll = offset,
            Remaining(slot) => p.remaining[slot] = !p.remaining[slot],
            Scrub(slot, cmd) => {
                p.scrubbing = Some(scrub::Drag::new(&self.state.media, slot, cmd));
            }
            CancelDrag => self.cancel_media_drag(),
            Release(slot) => {
                if let Some(drag) = p.scrubbing.take() {
                    let cmd = drag.command.clone();
                    self.send_media_if(slot, move |view| {
                        // An unchanged offset would restart a running video.
                        drag.current(view, slot)
                            && !matches!(drag.command, Command::Offset(ms) if ms == view.decks[slot].offset)
                    }, cmd)?
                }
            }
            Capture => {
                let (epoch, image) = p
                    .submitted
                    .clone()
                    .filter(|(e, _)| *e == self.state.media.epoch)
                    .ok_or(Error::Invalid("Wait for a submitted video frame"))?;
                p.request(move || {
                    let png = decode::snapshot_png(&image).map_err(Error::Invalid)?;
                    Ok(Ready::Capture(epoch, image.pts_us, png))
                })?;
            }
            Grant | Revoke => {
                // A revocation that races the five-minute expiry must never
                // turn into permission for another frame.
                let route = (matches!(c, Grant) && self.state.media.grant.is_none())
                    .then(|| self.active.plan.route.clone());
                let (call, epoch) = (self.active.call, self.state.media.epoch);
                self.db.run(move |h| h.allow_frame(call, epoch, route))?;
                self.state.media = self.db.snapshot().media;
            }
            Unshare => {
                p.attached = None;
                self.active.preview = Default::default();
            }
            Cinema => {
                p.cinema = !p.cinema;
                p.open = false;
                p.close_playlist();
                p.scrubbing = None;
            }
        }
        Ok(())
    }
    pub(super) fn poll_media(&mut self) -> Result<()> {
        let Some(rx) = &self.media.pending else {
            return Ok(());
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => Err(Error::Invalid("Media task stopped")),
        };
        self.media.pending = None;
        match result {
            Err(Error::Cancelled) => (),
            Err(e) => return Err(e),
            Ok(Ready::Playlist(list)) => self.media.list = Some(list),
            Ok(Ready::File(path, replace)) => {
                self.send_media(self.media.slot, Command::Load(vec![path], replace))?
            }
            Ok(Ready::Capture(epoch, pts, data)) => {
                let call = self.active.call;
                self.db.run(move |h| h.valid_frame(call, epoch))?;
                self.media.attached = Some((epoch, pts, data));
                self.active.preview = Default::default();
                self.active.status =
                    "Video frame ready. Send attaches it to this conversation.".into();
                self.media.open = false;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
