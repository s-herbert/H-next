//! Built-in Media settings and the local catalog browser.
use super::{Control, Ready};
use crate::player::{
    Enabled, Member,
    library::{self, PAGE, Page, Scan},
};
use crate::scratch::{Element, Fill, Input, Renderer, Scratch, Theme, look};
use h_call::store::{Error, Result};
use iced_widget::{column, row, text};
use look::{button, heading, hint, section, text_input};

#[derive(Default)]
pub(super) struct Panel {
    folder: String,
    query: String,
    offset: usize,
    page: Page,
    forget: bool,
    replace: bool,
}
#[derive(Debug, Clone)]
pub enum Action {
    Set(Enabled),
    Folder(String),
    Index,
    Replace(bool),
    Forget(bool),
    Clear,
    Search(String),
    Rows(usize),
    Rate(u32, u8),
    Play(u32, usize),
}
fn input(action: Action) -> Input {
    Input::Plugin(Control::Media(action))
}
impl Scratch {
    pub(super) fn refresh_library(&mut self) -> Result<()> {
        let p = &mut self.plugins.official;
        if !self.state.media.enabled.library {
            *p = Panel::default();
            return Ok(());
        }
        let query = p.query.clone();
        let offset = p.offset;
        p.page = self
            .db
            .run(move |h| Ok(h.player.library.page(&query, offset)))?;
        if p.folder.is_empty() {
            p.folder.clone_from(&p.page.root)
        }
        Ok(())
    }
    pub(super) fn update_catalog(&mut self, owner: u64, scan: Option<Scan>) -> Result<()> {
        self.db.run(move |h| {
            if h.player.owner(Member::Library) != Some(owner) {
                return Err(Error::Invalid("Library activation changed"));
            }
            h.player.library.replace(&mut h.db, scan)
        })?;
        self.plugins.official = Panel::default();
        self.refresh_library()
    }
    pub(super) fn official(&mut self, action: Action) -> Result<()> {
        use Action::*;
        let p = &mut self.plugins.official;
        match action {
            Set(next) => {
                self.db.run(move |h| h.configure_media(next))?;
                self.state.media = self.db.snapshot().media;
                self.media.reconfigure(next);
                self.refresh_library()?;
            }
            Folder(s) => {
                p.folder = s;
                p.replace = false;
                p.forget = false
            }
            Replace(yes) => p.replace = yes,
            Index | Clear => {
                if matches!(action, Clear) && !p.forget {
                    return Err(Error::Invalid("Review removal first"));
                }
                let root = p.folder.trim().trim_matches('"').to_string();
                if matches!(action, Index)
                    && !p.page.root.is_empty()
                    && root != p.page.root
                    && !p.replace
                {
                    p.replace = true;
                    return Ok(());
                }
                p.replace = false;
                let owner = self.db.run(|h| {
                    h.player
                        .owner(Member::Library)
                        .ok_or(Error::Invalid("Enable Library first"))
                })?;
                if matches!(action, Clear) {
                    self.update_catalog(owner, None)?
                } else {
                    self.plugins
                        .request(move || Ok(Ready::Catalog(owner, library::scan(root.into())?)))?
                }
            }
            Forget(b) => {
                p.replace = false;
                p.forget = b
            }
            Search(q) => {
                p.query = q;
                p.offset = 0;
                self.refresh_library()?
            }
            Rows(offset) => {
                p.offset = offset;
                self.refresh_library()?
            }
            Rate(id, rating) => {
                self.db
                    .run(move |h| h.player.library.rate(&mut h.db, id, rating))?;
                self.refresh_library()?;
            }
            Play(id, slot) => {
                let call = self.active.call;
                self.db.run(move |h| h.play_catalog(call, slot, id))?;
                self.state.media = self.db.snapshot().media;
            }
        }
        Ok(())
    }
    pub(super) fn official_view(&self) -> Element<'_, Input, Theme, Renderer> {
        use Action::*;
        let enabled = self.state.media.enabled;
        let p = &self.plugins.official;
        let ready = !self.plugins.busy();
        let mut body = column![
            heading("Media · Official plugins"),
            row![
                button("Enable all").on_press_maybe(
                    (enabled != Enabled::ALL && ready).then(|| input(Set(Enabled::ALL)))
                ),
                button("Disable all").on_press_maybe(
                    (enabled != Enabled::OFF && ready).then(|| input(Set(Enabled::OFF)))
                )
            ]
            .spacing(8)
        ]
        .spacing(10);
        if let Some(message) = self.state.media.problem {
            body = body.push(text(message).color(look::WARN));
        }
        for (m, title) in [
            (Member::Library, "Media Library"),
            (Member::Audio, "Audio · Listening and ambient"),
            (Member::Video, "Video"),
        ] {
            let on = enabled.has(m);
            body = body.push(
                row![
                    text(title).width(Fill),
                    button(if on { "Disable" } else { "Enable" })
                        .on_press_maybe(ready.then(|| input(Set(enabled.with(m, !on)))))
                ]
                .spacing(8),
            );
        }
        if enabled.library {
            let index_label = if p.replace {
                "Replace index"
            } else if p.folder == p.page.root && !p.folder.is_empty() {
                "Refresh"
            } else {
                "Index"
            };
            let index = button(index_label)
                .on_press_maybe((ready && !p.folder.trim().is_empty()).then(|| input(Index)));
            body=body.push(hint("Index a trusted local folder and its subfolders. Allow browsing and playback in Tools for each preset. Browsing shares relative names and ratings with the model."))
                .push(row![text_input("Absolute folder path",&p.folder).on_input(|v|input(Folder(v))).width(Fill),index].spacing(8));
            if p.replace {
                body=body.push(hint("Replacing the folder clears previous ratings and history. Existing playlists stay in place."))
                    .push(button("Cancel").on_press(input(Replace(false))));
            }
            if !p.page.root.is_empty() {
                body = body.push(text(format!("Indexed folder · {}", p.page.root)));
                if p.forget {
                    body=body.push(hint("Clear the index, ratings and playback history? Files and conversation playlists stay in place."))
                        .push(row![button("Clear index").on_press(input(Clear)),button("Cancel").on_press(input(Forget(false)))].spacing(8));
                } else {
                    body = body.push(
                        button("Forget folder…").on_press_maybe(ready.then(|| input(Forget(true)))),
                    );
                }
                body = body
                    .push(
                        text_input("Find a title or folder", &p.query)
                            .on_input(|v| input(Search(v))),
                    )
                    .push(
                        row![
                            text(format!("{} matches", p.page.total)).width(Fill),
                            button("Previous").on_press_maybe(
                                (p.offset > 0).then(|| input(Rows(p.offset.saturating_sub(PAGE))))
                            ),
                            button("Next").on_press_maybe(
                                (p.offset + PAGE < p.page.total)
                                    .then(|| input(Rows(p.offset + PAGE)))
                            )
                        ]
                        .spacing(6),
                    );
                for &(id, ref name, rating, video) in &p.page.rows {
                    let slot = usize::from(!video);
                    body = body.push(text(format!("[{id}] {name}")).size(14)).push(
                        row![
                            button("Play")
                                .on_press_maybe(enabled.slot(slot).then(|| input(Play(id, slot)))),
                            button(text(if rating == 5 {
                                "Clear rating · 5/5".to_owned()
                            } else {
                                format!("Rating {rating}/5 · +1")
                            }))
                            .on_press(input(Rate(id, (rating + 1) % 6)))
                        ]
                        .spacing(8),
                    )
                }
            }
        }
        section(body).id("official-media").into()
    }
}

#[test]
fn official_media_panel_scans_only_on_request_and_hides_disabled_players() -> Result<()> {
    use Action::*;
    let tmp = tempfile::tempdir()?;
    std::fs::write(tmp.path().join("Calm.wav"), b"audio")?;
    let mut app = Scratch::new()?;
    app.plugin_control(Control::Open)?;
    let enabled = app.state.media.enabled.with(Member::Library, true);
    app.handle(input(Set(enabled)))?;
    app.handle(input(Folder(tmp.path().display().to_string())))?;
    assert_eq!(app.plugins.official.page.total, 0);
    app.handle(input(Index))?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.plugins.busy() {
        app.poll_plugins()?;
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    app.handle(input(Search("cal".into())))?;
    assert_eq!(app.plugins.official.page.total, 1);
    let item = app.plugins.official.page.rows[0].0;
    app.handle(input(Rate(item, 5)))?;
    assert_eq!(app.plugins.official.page.rows[0].2, 5);
    let call = app.active.call;
    let tools = || {
        move |h: &mut crate::host::Engine| {
            Ok(h.inventory(call)?
                .into_iter()
                .map(|e| e.spec.name)
                .collect::<Vec<_>>())
        }
    };
    assert!(app.db.run(tools())?.contains(&"play_audio".into()));
    app.handle(input(Set(enabled.with(Member::Audio, false))))?;
    let inventory = app.db.run(tools())?;
    assert!(!inventory.contains(&"play_audio".into()));
    assert!(inventory.contains(&"play_video".into()));
    app.handle(input(Set(Enabled {
        library: false,
        audio: false,
        video: false,
    })))?;
    assert!(app.plugins.official.page.root.is_empty());
    assert!(
        app.db
            .run(tools())?
            .iter()
            .all(|name| matches!(name.as_str(), "voice_fx" | "start_sidequest"))
    );
    app.handle(input(Set(enabled)))?;
    assert_eq!(app.plugins.official.page.rows[0].2, 5);
    app.handle(input(Forget(true)))?;
    app.handle(input(Clear))?;
    assert!(app.plugins.official.page.root.is_empty());
    assert!(tmp.path().join("Calm.wav").exists());
    Ok(())
}
