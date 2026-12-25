//! The host renders controls declared by a reviewed package. Editing a
//! control and invoking a tool are separate operations.
use super::*;
use crate::{
    plugins::{Package, Review},
    tools::Repeat,
};
use iced_widget::{column, pick_list, slider};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc};

#[derive(Clone, Debug)]
pub enum Control {
    Open,
    Close,
    Choose,
    Cancel,
    ReviewReset,
    ResetCatalog,
    RetryDisable,
    Install,
    Enable(String),
    Disable(u64),
    Reload(u64, String),
    Remove(String),
    Uninstall(String, bool),
    Invoke(u64, String, Value),
    Gain(u64, u32),
    Hold(u64, bool),
    Off(u64),
    Field(String, String, String),
    Repeat(u64, Id, Id),
}

enum Ready {
    Read(Box<Review>),
    Installed(Box<Package>),
    Removed,
}

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    list: Vec<Package>,
    fields: BTreeMap<(String, String), String>,
    review: Option<Review>,
    removing: Option<String>,
    resetting: bool,
    repeats: Vec<Repeat>,
    target: Option<Id>,
    work: Option<mpsc::Receiver<Result<Ready>>>,
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.work.is_some()
    }
    fn request(&mut self, f: impl FnOnce() -> Result<Ready> + Send + 'static) -> Result<()> {
        if self.work.is_some() {
            return Err(Error::Invalid("Wait for the current package operation"));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("package-io".into())
            .spawn(move || {
                let _ = tx.send(f());
            })?;
        self.work = Some(rx);
        Ok(())
    }
    fn delete(&mut self, package: Package, root: PathBuf) -> Result<()> {
        self.request(move || {
            // A recently disabled process may still be releasing its image.
            for _ in 0..15 {
                match package.remove(&root) {
                    Ok(()) => return Ok(Ready::Removed),
                    Err(Error::Io(ref e)) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        std::thread::sleep(std::time::Duration::from_millis(60))
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(Error::Invalid(
                "Unregistered. Files are still in use in the profile plugins folder.",
            ))
        })
    }
}

impl Scratch {
    pub(super) fn list_plugins(&mut self) -> Result<()> {
        let target = self.active.deck.get(self.active.index).map(|p| p.assistant);
        let call = self.active.call;
        let (list, repeats) = self.db.run(move |h| {
            let repeats = if let Some(reply) = target {
                h.repeats(call, reply)?
            } else {
                vec![]
            };
            Ok((h.plugins.installed(), repeats))
        })?;
        self.plugins.list = list;
        self.plugins.repeats = repeats;
        self.plugins.target = target;
        Ok(())
    }
    pub(super) fn poll_plugins(&mut self) -> Result<()> {
        if let Some(rx) = &self.plugins.work {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(Error::Invalid("Package operation failed"))
                }
            };
            self.plugins.work = None;
            match result {
                Ok(Ready::Read(review)) => self.plugins.review = Some(*review),
                Ok(Ready::Installed(package)) => {
                    let result = self.db.run(move |h| {
                        let previous = h.plugins.register(&mut h.db, *package)?;
                        h.sync();
                        Ok((previous, h.plugins.root.clone()))
                    });
                    let (previous, root) = match result {
                        Ok(saved) => saved,
                        Err(e) => {
                            // The immutable directory may have already existed.
                            // A failed registration never authorizes its removal.
                            self.active.status =
                                format!("Package files remain on disk. Installation failed. {e}");
                            return Ok(());
                        }
                    };
                    if let Some(previous) = previous {
                        self.plugins.delete(previous, root)?;
                    }
                    self.active.status = "Installed. Enable separately to run this code.".into();
                    self.list_plugins()?
                }
                Ok(Ready::Removed) => self.list_plugins()?,
                Err(Error::Cancelled) => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    pub(super) fn plugin_control(&mut self, c: Control) -> Result<()> {
        // A failed persistence operation can still revoke the live activation.
        let result = self.change_plugin(c);
        let prior = self.state.plugin.activation;
        let snapshot = self.db.snapshot();
        self.state.ongoing = snapshot.ongoing;
        self.state.plugin = snapshot.plugin;
        if prior != self.state.plugin.activation {
            self.plugins.fields.clear();
            self.list_plugins()?;
        }
        result
    }
    fn change_plugin(&mut self, c: Control) -> Result<()> {
        use Control::*;
        match c {
            Open => {
                self.cancel_mic();
                self.plugins.open = true;
                self.plugins.resetting = false;
                self.close_setup();
                self.sound.open = false;
                #[cfg(feature = "media")]
                {
                    self.media.open = false;
                }
                self.list_plugins()?;
            }
            Close => {
                self.plugins.open = false;
                self.plugins.review = None;
                self.plugins.removing = None;
                self.plugins.resetting = false;
            }
            Choose => self.plugins.request(|| {
                let path = crate::files::choose(crate::files::Kind::Package)?;
                Ok(Ready::Read(Box::new(Review::read(path)?)))
            })?,
            Install => {
                let doc = self
                    .plugins
                    .review
                    .take()
                    .ok_or(Error::Invalid("Review a package first"))?;
                let (doc, root) = self.db.run(move |h| {
                    h.plugins.check_install(&doc.package)?;
                    Ok((doc, h.plugins.root.clone()))
                })?;
                self.plugins
                    .request(move || Ok(Ready::Installed(Box::new(doc.install(&root)?))))?;
            }
            Cancel => {
                self.plugins.review = None;
                self.plugins.removing = None;
                self.plugins.resetting = false;
            }
            ReviewReset => self.plugins.resetting = self.state.plugin.catalog_unavailable,
            ResetCatalog => {
                if !self.plugins.open || !self.plugins.resetting {
                    return Err(Error::Invalid("Review the reset first"));
                }
                self.db.run(|h| {
                    h.plugins.reset_catalog(&mut h.db)?;
                    h.sync();
                    Ok(())
                })?;
                self.plugins.resetting = false;
                self.active.status =
                    "Plugin list reset. Review packages before reinstalling.".into();
                self.list_plugins()?;
            }
            RetryDisable => {
                self.db.run(|h| {
                    h.plugins.retry_disable(&mut h.db)?;
                    h.sync();
                    Ok(())
                })?;
                self.active.status = "Plugin will stay off when this profile opens.".into();
            }
            Enable(name) => self.db.run(move |h| h.enable(&name))?,
            Disable(owner) => self.db.run(move |h| h.disable(owner))?,
            Reload(owner, name) => self.db.run(move |h| {
                h.disable(owner)?;
                h.enable(&name)
            })?,
            Remove(name) => self.plugins.removing = Some(name),
            Uninstall(id, forget) => {
                if self.plugins.removing.as_ref() != Some(&id) {
                    return Err(Error::Invalid("Choose the plugin to remove"));
                }
                let (package, root) = self.db.run(move |h| {
                    let package = h.plugins.uninstall(&mut h.db, &id, forget)?;
                    h.sync();
                    Ok((package, h.plugins.root.clone()))
                })?;
                self.plugins.removing = None;
                self.plugins.delete(package, root)?;
                self.list_plugins()?;
            }
            Hold(owner, held) => self.db.run(move |h| h.plugin_hold(owner, held))?,
            Gain(owner, value) => self.db.run(move |h| h.plugin_gain(owner, value))?,
            Off(owner) => self.db.stop_plugin(owner)?,
            Field(name, key, value) => {
                self.plugins.fields.insert((name, key), value);
            }
            Invoke(owner, name, args) => self.db.run(move |h| h.invoke(owner, &name, args))?,
            Repeat(owner, reply, id) => {
                let call = self.active.call;
                self.db.run(move |h| h.repeat(call, reply, owner, id))?
            }
        }
        Ok(())
    }
    pub(super) fn plugin_view(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        let msg = Input::Plugin;
        let panel = &self.plugins;
        let live = &self.state.plugin;
        let owner = live.activation;
        let mut body = column![].spacing(12);
        if let Some(problem) = live.problem {
            body = body.push(text(problem))
        }
        if live.disable_unsaved {
            body = body.push(button("Keep disabled on startup").on_press(msg(RetryDisable)));
        }
        if let Some(doc) = &live.manifest {
            body = body
                .push(text(format!("{}    ·    {}", doc.label, live.status)).size(21))
                .push(
                    row![
                        button(if live.held {
                            "Resume signal"
                        } else {
                            "Pause signal"
                        })
                        .on_press_maybe(live.can_hold.then_some(msg(Hold(owner, !live.held)))),
                        text("Gain"),
                        slider(0..=1000, live.gain, move |v| msg(Gain(owner, v))),
                        text(format!(
                            "{}%    Peak {:.1}%",
                            live.gain / 10,
                            live.peak as f32 / 10.
                        ))
                    ]
                    .spacing(9),
                );
            let mut row = row![].spacing(5);
            for c in &doc.controls {
                row = row.push(button(text(&c.label)).on_press_maybe(
                    (!live.busy).then(|| msg(Invoke(owner, c.tool.clone(), c.args.clone()))),
                ))
            }
            body = body.push(row.wrap());
            for spec in &doc.tools {
                if spec.name == doc.stop.tool {
                    body = body.push(
                        button(if live.held { "End signal" } else { "Fade out" }).on_press_maybe(
                            (live.audible && !live.busy && !self.state.paused).then(|| {
                                msg(Invoke(owner, spec.name.clone(), serde_json::json!({})))
                            }),
                        ),
                    );
                    continue;
                }
                body = body.push(text(&spec.name).size(19));
                let mut args = serde_json::json!({});
                let mut valid = true;
                for (key, field) in &spec.fields {
                    let name = spec.name.clone();
                    let k = key.clone();
                    let current = panel
                        .fields
                        .get(&(name.clone(), k.clone()))
                        .map(String::as_str)
                        .unwrap_or("");
                    let change = move |v| msg(Field(name.clone(), k.clone(), v));
                    let mut group = row![text(key).width(132)].spacing(8);
                    match &field.kind {
                        h_sdk::Kind::Choice(options) => {
                            let options = std::iter::once("Default".to_owned())
                                .chain(options.iter().cloned())
                                .collect::<Vec<_>>();
                            let selected = if current.is_empty() {
                                "Default"
                            } else {
                                current
                            };
                            group = group.push(pick_list(
                                options,
                                Some(selected.to_owned()),
                                move |v| change(if v == "Default" { String::new() } else { v }),
                            ));
                            if !current.is_empty() {
                                args[key] = current.into();
                            }
                        }
                        kind => {
                            group = group
                                .push(text_input("Default", current).on_input(change).width(140));
                            if !current.is_empty() {
                                if matches!(kind, h_sdk::Kind::Text { .. }) {
                                    args[key] = current.into()
                                } else if let Ok(v) = current.trim().parse::<serde_json::Number>() {
                                    args[key] = v.into()
                                } else {
                                    valid = false
                                }
                            }
                        }
                    }
                    body = body.push(group.push(text(&field.description).size(14).width(Fill)))
                }
                body = body.push(
                    button("Apply custom settings").on_press_maybe(
                        (!live.busy && valid && spec.accepts(&args))
                            .then(|| msg(Invoke(owner, spec.name.clone(), args))),
                    ),
                );
            }
        } else if owner != 0 {
            body = body.push(
                row![
                    text("Starting…"),
                    button("Disable").on_press(msg(Disable(owner)))
                ]
                .spacing(8),
            )
        }
        if let Some(reply) = panel.target
            && !panel.repeats.is_empty()
        {
            body = body.push(text("Last actions on this path").size(21));
            for item in &panel.repeats {
                body = body.push(row![
                    text(format!(
                        "{} / {}   {}\n{}",
                        item.package,
                        item.tool,
                        item.args,
                        if item.source == reply {
                            "This reply"
                        } else {
                            "Earlier on this path"
                        }
                    ))
                    .width(Fill),
                    button(if item.owner.is_some() {
                        "Run again"
                    } else {
                        "Unavailable"
                    })
                    .on_press_maybe(
                        item.owner
                            .filter(
                                |&id| id == crate::tools::VOICE_FX || (!live.busy && id == owner)
                            )
                            .map(|id| msg(Repeat(id, reply, item.id)))
                    )
                ])
            }
        }
        body=body.push(text("Local packages").size(22))
            .push(text("Installed packages stay off until enabled. Enabling a package runs trusted code on this computer whenever this profile opens. A single plugin can use stereo output at a time. Allow model actions separately in Setup › Tools.").size(15));
        if live.catalog_unavailable {
            if panel.resetting {
                body = body
                    .push(text("Discard the saved plugin list and all startup permissions? Package files, gain settings and conversation history will remain. Review and reinstall each trusted package to use it again."))
                    .push(row![
                        button("Discard plugin list").on_press(msg(ResetCatalog)),
                        button("Cancel").on_press(msg(Cancel))
                    ].spacing(8));
            } else {
                body = body.push(button("Reset plugin list…").on_press(msg(ReviewReset)));
            }
        } else if panel.busy() {
            body = body.push(text("Checking local files…"))
        } else if let Some(review) = &panel.review {
            let m = &review.package.manifest;
            let replacing = panel.list.iter().any(|p| p.manifest.id == m.id);
            let blocked = live.manifest.as_ref().is_some_and(|d| d.id == m.id);
            body = body
                .push(text(format!("{}   {}   ·   {}", m.label, m.version, m.id)).size(21))
                .push(text(&m.summary))
                .push(
                    text(format!(
                        "From {}\nSDK {} through {}   ·   {:?}\nSHA-256  {}",
                        review.source.display(),
                        m.sdk_min,
                        m.sdk_max,
                        m.capabilities,
                        review.package.fingerprint
                    ))
                    .size(15),
                )
                .push(text(format!("Variable   {}", m.variable())));
            for t in &m.tools {
                body = body.push(text(format!(
                    "{}   ·   {}{}",
                    t.name,
                    t.description,
                    if t.replayable {
                        "   ·   Replayable"
                    } else {
                        ""
                    }
                )))
            }
            body=body.push(text("This executable can access your computer and files. The checksum detects changes. It cannot verify who wrote the code. Install only from a source you trust."));
            if !m.compatible() {
                body = body.push(text("Incompatible SDK or package format."))
            }
            if blocked {
                body = body.push(text("Disable the installed copy first."))
            }
            body = body.push(
                row![
                    button(if replacing {
                        "Replace installed version"
                    } else {
                        "Install disabled"
                    })
                    .on_press_maybe((!blocked && m.compatible()).then_some(msg(Install))),
                    button("Cancel").on_press(msg(Cancel))
                ]
                .spacing(8),
            )
        } else if let Some(id) = &panel.removing {
            body = body
                .push(text(format!(
                    "Uninstall {id}? Conversation history and per-preset overrides will remain."
                )))
                .push(
                    row![
                        button("Keep gain setting").on_press(msg(Uninstall(id.clone(), false))),
                        button("Remove gain setting").on_press(msg(Uninstall(id.clone(), true))),
                        button("Cancel").on_press(msg(Cancel))
                    ]
                    .spacing(6)
                    .wrap(),
                )
        } else {
            for package in &panel.list {
                let m = &package.manifest;
                let mut group =
                    row![text(format!("{} {}   ·   {}", m.label, m.version, m.id)).width(Fill)]
                        .spacing(6);
                if live.manifest.as_ref().is_some_and(|d| d.id == m.id) {
                    group = group
                        .push(button("Reload").on_press(msg(Reload(owner, m.id.clone()))))
                        .push(button("Disable").on_press(msg(Disable(owner))))
                } else {
                    group = group
                        .push(
                            button(if m.compatible() {
                                "Enable"
                            } else {
                                "Incompatible"
                            })
                            .on_press_maybe(
                                (owner == 0 && m.compatible()).then(|| msg(Enable(m.id.clone()))),
                            ),
                        )
                        .push(
                            button("Remove").on_press_maybe(
                                (owner == 0 || live.manifest.is_some())
                                    .then(|| msg(Remove(m.id.clone()))),
                            ),
                        )
                }
                body = body.push(group)
            }
            body = body.push(button("Review a local package…").on_press(msg(Choose)))
        }
        container(
            column![
                row![
                    text("H-next   /   Plugins").width(Fill),
                    button("Stop signal").on_press_maybe((owner != 0).then_some(msg(Off(owner)))),
                    button("Stop turn").on_press_maybe(self.state.active.map(|_| Input::Stop)),
                    button("Back to call").on_press(msg(Close))
                ]
                .spacing(8),
                scrollable(body.padding(8)).height(Fill),
                text(self.panel_status()).size(15)
            ]
            .height(Fill)
            .spacing(12),
        )
        .padding(20)
        .into()
    }
}

#[test]
fn resetting_a_broken_plugin_list_requires_confirmation_and_keeps_gain() -> Result<()> {
    use Control::*;
    let dir = tempfile::tempdir()?;
    let profile = crate::profile::Profile::parse(dir.path(), std::iter::empty(), false)?;
    let mut db = profile.open()?;
    db.prefer("plugins", &"damaged")?;
    db.prefer("plugin_gain.tone", &270)?;
    drop(db);
    let mut app = Scratch::profile(profile)?;
    app.plugin_control(Open)?;
    assert!(app.state.plugin.catalog_unavailable);
    assert!(app.plugin_control(ResetCatalog).is_err());
    app.plugin_control(ReviewReset)?;
    app.plugin_control(Cancel)?;
    assert!(app.plugin_control(ResetCatalog).is_err());
    app.plugin_control(ReviewReset)?;
    app.plugin_control(Close)?;
    app.plugin_control(Open)?;
    assert!(app.plugin_control(ResetCatalog).is_err());
    assert_eq!(
        app.db
            .run(|h| h.db.preference::<String>("plugins"))?
            .as_deref(),
        Some("damaged")
    );
    app.plugin_control(ReviewReset)?;
    app.plugin_control(ResetCatalog)?;
    assert!(!app.state.plugin.catalog_unavailable && app.state.plugin.problem.is_none());
    assert_eq!(app.state.plugin.activation, 0);
    assert_eq!(
        app.db.run(|h| h.db.preference::<u32>("plugin_gain.tone"))?,
        Some(270)
    );
    Ok(())
}
