//! The host renders controls declared by a reviewed package. Editing a
//! control and invoking a tool are separate operations.
use super::*;
use crate::{
    plugins::{Package, Review},
    tools::Repeat,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc};

#[cfg(feature = "media")]
mod official;
mod panel;

#[derive(Clone, Debug)]
pub enum Control {
    #[cfg(feature = "media")]
    Media(official::Action),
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
    #[cfg(feature = "media")]
    Catalog(u64, crate::player::library::Scan),
    Read(Box<Review>),
    Installed(Box<Package>),
    Removed,
}

#[derive(Default)]
pub(super) struct Panel {
    #[cfg(feature = "media")]
    official: official::Panel,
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
        #[cfg(feature = "media")]
        self.refresh_library()?;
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
                #[cfg(feature = "media")]
                Ok(Ready::Catalog(owner, scan)) => self.update_catalog(owner, Some(scan))?,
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
            #[cfg(feature = "media")]
            Media(action) => self.official(action)?,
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
