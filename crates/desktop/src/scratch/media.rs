//! A manual local player. Opening a playlist never grants a model access
//! to the filesystem. The user can attach a frame or permit one inspection.
use super::*;
use crate::{
    files as local,
    player::{Command, LABELS, format_time},
};
use h_call::media::{MAX_FILES, Repeat};
use h_stage::{Frame, decode};
use iced_widget::{column, slider};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Clone, Debug)]
pub enum Control {
    Panel,
    Tab(usize),
    Choose(bool),
    Drop(PathBuf),
    Load,
    Discard,
    Apply(Command),
    Seek(i32),
    Offset(i32),
    Release,
    Capture,
    Grant,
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
    scrubbing: Option<Command>,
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
        if self.media.open || !self.editing() {
            let m = &self.state.media;
            self.media.submitted = m.picture.clone().map(|p| (m.epoch, p));
        } else {
            self.media.submitted = None
        }
        self.db
            .displayed
            .update(self.active.call, self.media.submitted.clone())
    }
    fn send_media(&mut self, cmd: Command) -> Result<()> {
        let (slot, call) = (self.media.slot, self.active.call);
        self.db.run(move |h| h.media(call, slot, cmd))?;
        self.state.media = self.db.snapshot().media;
        self.state.ongoing = self.db.snapshot().ongoing;
        Ok(())
    }
    pub(super) fn media_control(&mut self, c: Control) -> Result<()> {
        use Control::*;
        let p = &mut self.media;
        match c {
            Panel => {
                p.open = !p.open;
                p.scrubbing = None;
                p.list = None;
                p.pending = None;
                self.close_setup();
                self.sound.open = false;
                self.cancel_mic();
            }
            Tab(slot) if slot < LABELS.len() && !p.working() => {
                p.slot = slot;
                p.scrubbing = None;
            }
            Tab(_) => {}
            Choose(replace) => {
                p.request(move || read(local::choose(local::Kind::Media)?, replace))?
            }
            Drop(path) => {
                if !p.open {
                    p.slot = if decode::supported(&path) == Some(decode::Kind::Video) {
                        0
                    } else {
                        1
                    };
                }
                if playlist(&path) {
                    p.open = true;
                    p.request(move || read(path, false))?
                } else {
                    self.send_media(Command::Load(vec![path], false))?;
                }
            }
            Load => {
                let list = p
                    .list
                    .take()
                    .ok_or(Error::Invalid("Review a playlist first"))?;
                self.send_media(Command::Load(list.files, list.replace))?;
            }
            Apply(cmd) => {
                p.scrubbing = None;
                self.send_media(cmd)?;
            }
            Discard => {
                p.list = None;
                p.pending = None;
            }
            Seek(ms) => p.scrubbing = Some(Command::Seek(i64::from(ms) * 1000)),
            Offset(ms) => p.scrubbing = Some(Command::Offset(ms)),
            Release => {
                if let Some(cmd) = p.scrubbing.take() {
                    self.send_media(cmd)?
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
            Grant => {
                let route = self
                    .state
                    .media
                    .grant
                    .is_none()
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
                self.send_media(Command::Load(vec![path], replace))?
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
    pub(super) fn media_view(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        let send = Input::Media;
        let apply = move |cmd| send(Apply(cmd));
        let p = &self.media;
        let m = &self.state.media;
        let item = &m.decks[p.slot];
        let mut tabs = row![].spacing(6);
        for (i, label) in LABELS.iter().enumerate() {
            let on = if m.decks[i].running { " · On" } else { "" };
            tabs = tabs.push(
                button(text(format!("{label}{on}")))
                    .on_press_maybe((i != p.slot).then_some(send(Tab(i)))),
            );
        }
        let mut body = column![
            tabs.wrap(),
            row![
                button("Open…").on_press(send(Choose(true))),
                button("Add…").on_press(send(Choose(false))),
                button("Shuffle").on_press(apply(Command::Shuffle)),
                button("Keep current").on_press(apply(Command::Keep)),
                button("Clear").on_press(apply(Command::Clear))
            ]
            .spacing(7)
            .wrap()
        ]
        .spacing(10);
        if p.working() {
            body = body.push(row![
                text("Reading selection…").width(Fill),
                button("Cancel").on_press(send(Discard))
            ]);
        }
        if let Some(list) = &p.list {
            body = body
                .push(text(format!(
                    "{} local entries, {} unsupported. Review the paths before loading.",
                    list.files.len(),
                    list.ignored
                )))
                .push(
                    row![
                        button("Load these files").on_press(send(Load)),
                        button("Cancel").on_press(send(Discard))
                    ]
                    .spacing(10),
                );
            for path in &list.files {
                body = body.push(text(path.display().to_string()).size(14))
            }
        } else if !item.labels.is_empty() {
            let title = &item.labels[item.index];
            let pos = match p.scrubbing {
                Some(Command::Seek(us)) => us,
                _ => item.position,
            };
            let offset = match p.scrubbing {
                Some(Command::Offset(ms)) => ms,
                _ => item.offset,
            };
            let status = if self.state.paused {
                "Experience paused"
            } else if item.waiting {
                "Buffering"
            } else if item.running {
                "Playing"
            } else if item.done {
                "Finished"
            } else {
                "Paused"
            };
            let length = item.duration.map_or_else(|| "—".into(), format_time);
            body = body
                .push(text(title).size(21))
                .push(text(format!(
                    "{}   ·   {} of {}   ·   Peak {}%",
                    item.error.unwrap_or(status),
                    format_time(pos),
                    length,
                    item.peak / 10
                )))
                .push(
                    row![
                        button("Previous").on_press(apply(Command::Prev)),
                        button(if item.running { "Pause" } else { "Play" }).on_press(apply(
                            if item.running {
                                Command::Pause
                            } else {
                                Command::Play
                            }
                        )),
                        button("Stop").on_press(apply(Command::Stop)),
                        button("Next").on_press(apply(Command::Next)),
                        button(text(format!("Repeat {:?}", item.repeat))).on_press(apply(
                            Command::Loop(match item.repeat {
                                Repeat::Off => Repeat::One,
                                Repeat::One => Repeat::All,
                                Repeat::All => Repeat::Off,
                            })
                        ))
                    ]
                    .spacing(6)
                    .wrap(),
                );
            if let Some(duration) = item.duration {
                let end = (duration / 1000).max(1) as i32;
                body = body.push(
                    slider(0..=end, ((pos / 1000) as i32).min(end), move |v| {
                        send(Seek(v))
                    })
                    .on_release(send(Release)),
                );
            }
            body = body.push(
                row![
                    button(if item.muted { "Unmute" } else { "Mute" })
                        .on_press(apply(Command::Mute(!item.muted))),
                    slider(0..=1000, item.volume, move |v| apply(Command::Volume(v))),
                    text(format!("{}%", item.volume / 10)).width(55)
                ]
                .spacing(8),
            );
            let mut speeds = row![text("Speed")].spacing(6);
            for speed in [500, 750, 1000, 1250, 1500, 2000] {
                speeds = speeds.push(
                    button(text(format!("{}×", speed as f32 / 1000.)).size(14)).on_press_maybe(
                        (item.speed != speed).then_some(apply(Command::Speed(speed))),
                    ),
                );
            }
            body = body.push(speeds.wrap());
            if p.slot == 0 {
                body = body
                    .push(text("Sound offset   ·   positive delays audio").size(15))
                    .push(
                        row![
                            slider(-20_000..=20_000, offset, move |v| send(Offset(v)))
                                .on_release(send(Release)),
                            text(format!("{offset} ms")).width(92),
                            button("−50").on_press(apply(Command::Offset(offset - 50))),
                            button("0").on_press(apply(Command::Offset(0))),
                            button("+50").on_press(apply(Command::Offset(offset + 50)))
                        ]
                        .spacing(4),
                    )
                    .push(
                        row![
                            text("Zoom").width(70),
                            slider(50..=400, m.zoom, move |v| apply(Command::Zoom(v))),
                            text(format!("{}%", m.zoom))
                        ]
                        .spacing(6),
                    );
                for (k, label) in ["Pan X", "Pan Y"].iter().enumerate() {
                    let pan = m.pan;
                    body = body.push(row![
                        text(*label).width(70),
                        slider(-100..=100, pan[k], move |v| {
                            let mut n = pan;
                            n[k] = v;
                            apply(Command::Pan(n))
                        })
                    ]);
                }
            }
            for (i, label) in item.labels.iter().enumerate() {
                body = body.push(
                    row![
                        button(text(format!("{}  {}", i + 1, label)).size(14))
                            .width(Fill)
                            .on_press(apply(Command::Choose(i))),
                        button("↑")
                            .on_press_maybe((i > 0).then(|| apply(Command::Reorder(i, i - 1)))),
                        button("↓").on_press_maybe(
                            (i + 1 < item.labels.len())
                                .then_some(apply(Command::Reorder(i, i + 1)))
                        ),
                        button("×").on_press(apply(Command::Remove(i)))
                    ]
                    .spacing(5),
                )
            }
        } else {
            body=body.push(text("Drop files here to build a playlist. Selected local paths stay in this conversation. Only file names appear in player variables."));
        }
        let panel = scrollable(body.padding(6)).height(Fill);
        if m.picture.is_none() {
            return panel.into();
        }
        let mut stage = h_stage::Scene::default();
        m.paint(&mut stage);
        row![
            column![stage.view(),text("Attach the current source image to your next message. This saves it as a regular chat attachment. Display time is estimated.").size(14),
                row![button("Attach frame").on_press_maybe((!self.running()&&!p.working()).then_some(send(Capture))),
                    button("Video only").on_press(send(Cinema))].spacing(6).wrap(),
                text("With inspect_video_frame enabled in Setup, the model can pause this video and receive one image on its next request. Permission lasts five minutes or until the source changes.").size(14),
                button(text(if let Some(model)=&m.grant{format!("Revoke frame for {model}")}else{
                    format!("Allow one frame for {} at {}",self.active.plan.route.model,self.active.plan.route.endpoint.host_str().unwrap_or("local"))
                })).on_press(send(Grant))].width(iced_wgpu::core::Length::FillPortion(2)).spacing(10),
            panel.width(iced_wgpu::core::Length::FillPortion(3))
        ].spacing(12).height(Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn wait_for(app: &mut Scratch, condition: impl Fn(&Scratch) -> bool) {
        let start = Instant::now();
        while !condition(app) {
            app.tick();
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "{} {:?}",
                app.active.status,
                app.state.media.decks[0].error
            );
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    #[test]
    fn submitted_source_only_and_invalidate_tap_on_seek_or_switch() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("movie.y4m");
        let mut data = b"YUV4MPEG2 W32 H18 F1:1 Ip A1:1 C420jpeg\n".to_vec();
        for t in 0..8 {
            data.extend(b"FRAME\n");
            data.extend([96 + t; 32 * 18 * 3 / 2]);
        }
        std::fs::write(&path, data)?;
        let mut app = Scratch::new()?;
        app.dropped(path);
        wait_for(&mut app, |v| v.state.media.picture.is_some());
        app.media_control(Control::Apply(Command::Pause))?;
        assert!(app.media_control(Control::Capture).is_err());
        app.submitted();
        app.media_control(Control::Capture)?;
        wait_for(&mut app, |v| v.media.attached.is_some());
        app.media_control(Control::Apply(Command::Seek(4_000_000)))?;
        assert!(app.handle(Input::Send).is_err());
        assert!(app.active.deck.is_empty());
        app.media_control(Control::Unshare)?;
        wait_for(&mut app, |v| {
            v.state
                .media
                .picture
                .as_ref()
                .is_some_and(|p| p.pts_us == 4_000_000)
        });
        app.submitted();
        app.media_control(Control::Capture)?;
        wait_for(&mut app, |v| v.media.attached.is_some());
        app.handle(Input::Send)?;
        let id = app.active.deck[0].user.unwrap();
        assert_eq!(app.db.run(move |h| h.db.attachments(id))?.len(), 1);
        app.handle(Input::Stop)?;
        app.media_control(Control::Capture)?;
        app.handle(Input::NewCall)?;
        assert!(app.media.attached.is_none());
        assert!(!app.media.working());
        assert!(app.state.media.picture.is_none());
        assert!(app.state.media.decks[0].labels.is_empty());
        Ok(())
    }
    #[test]
    fn playlist_requires_review_skips_remote_entries_and_never_follows_nested_lists() -> Result<()>
    {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("list.m3u8");
        std::fs::write(
            &path,
            "#EXTM3U\n./A.wav\nhttps://example.invalid/b.mp4\nmore.m3u8\n B.wav\n",
        )?;
        let Ready::Playlist(list) = read(path, true)? else {
            panic!()
        };
        assert_eq!(list.ignored, 2);
        assert_eq!(list.files.len(), 2);
        assert_eq!(list.files[1], folder.path().join("B.wav"));
        Ok(())
    }
}
