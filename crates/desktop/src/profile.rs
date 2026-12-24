//! Only the ordinary launcher resolves user paths and enables the OS vault.
//! Tests always inject a root and an in-memory key store.
use crate::scratch::stamp;
use h_call::store::{Error, Reader, Result, Store};
use std::{
    fs,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

const DEFAULT: &str = "native-v1";
const DAY: i64 = 86_400_000;
const KEEP: usize = 7;
#[derive(Clone)]
pub(crate) struct Profile {
    pub path: PathBuf,
    pub name: String,
    pub vault: bool,
}
fn slug(name: &str) -> bool {
    (1..=52).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !["con", "prn", "aux", "nul"].contains(&name)
        && !(name.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && name.as_bytes()[3].is_ascii_digit())
}
fn snapshot(s: &str, kind: &str) -> Option<i64> {
    let digits = s.strip_prefix(kind)?.strip_suffix(".sqlite")?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}
impl Profile {
    fn at(root: &Path, name: String, vault: bool) -> Result<Self> {
        if !slug(&name) {
            return Err(Error::Invalid(
                "Choose a lowercase profile ID with letters, digits and hyphens",
            ));
        }
        Ok(Self {
            path: root.join(&name),
            name,
            vault,
        })
    }
    pub fn user(args: impl Iterator<Item = String>) -> Result<Self> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(Error::Invalid("Windows local app data is unavailable"))?
            .join("H-next")
            .join("profiles");
        Self::parse(&root, args, true)
    }
    pub(crate) fn parse(
        root: &Path,
        mut args: impl Iterator<Item = String>,
        vault: bool,
    ) -> Result<Self> {
        let mut name = DEFAULT.into();
        let mut restore = None;
        while let Some(arg) = args.next() {
            match (arg.as_str(), args.next()) {
                ("--profile", Some(id)) => name = id,
                ("--restore", Some(file)) => restore = Some(file),
                _ => {
                    return Err(Error::Invalid(
                        "Use --profile <id> or --restore <backup filename>",
                    ));
                }
            }
        }
        let profile = Self::at(root, name, vault)?;
        if let Some(file) = restore {
            if snapshot(&file, "manual-")
                .or_else(|| snapshot(&file, "daily-"))
                .is_none()
            {
                return Err(Error::Invalid(
                    "Choose an H-next snapshot in the profile backups directory",
                ));
            }
            let source = profile.backups().join(file);
            if !fs::symlink_metadata(&source)?.is_file() {
                return Err(Error::Invalid("Choose a local snapshot file"));
            }
            let new = Self::at(root, format!("recovered-{}", stamp()), vault)?;
            fs::create_dir(&new.path)?;
            if let Err(err) = Reader::restore(&source, &new.database()) {
                // Only remove the fresh directory if it is still empty.
                let _ = fs::remove_dir(&new.path);
                return Err(err);
            }
            Ok(new)
        } else {
            Ok(profile)
        }
    }
    fn database(&self) -> PathBuf {
        self.path.join("call.sqlite")
    }
    pub fn backups(&self) -> PathBuf {
        self.path.join("backups")
    }
    pub fn open(&self) -> Result<Store> {
        fs::create_dir_all(&self.path)?;
        let path = self.database();
        if path.try_exists()? {
            Store::reopen(&path)
        } else {
            Store::create(&path)
        }
    }
}
fn rotate(dir: &Path) -> Result<()> {
    let mut owned = vec![];
    for file in fs::read_dir(dir)? {
        let f = file?;
        if f.file_type()?.is_file()
            && let Some(value) = f.file_name().to_str().and_then(|n| snapshot(n, "daily-"))
        {
            owned.push((value, f.path()));
        }
    }
    owned.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (_, path) in owned.into_iter().skip(KEEP) {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Backups {
    state: Option<(Profile, Reader)>,
    work: Option<JoinHandle<Result<String>>>,
    daily: Option<i64>,
    scheduled: Option<i64>,
    retry_after: Option<std::time::Instant>,
    pub status: String,
}
impl Backups {
    pub fn new(profile: &Profile, db: &Store) -> Result<Self> {
        Ok(Self {
            state: Some((profile.clone(), db.reader()?)),
            work: None,
            daily: None,
            scheduled: None,
            retry_after: None,
            status: String::new(),
        })
    }
    pub fn running(&self) -> bool {
        self.work.is_some()
    }
    pub fn start(&mut self, manual: bool) -> Result<()> {
        let Some((profile, reader)) = &self.state else {
            return Ok(());
        };
        let time = stamp();
        let day = time / DAY;
        if !manual
            && (self.daily == Some(day)
                || self
                    .retry_after
                    .is_some_and(|t| std::time::Instant::now() < t))
        {
            return Ok(());
        }
        if self.running() {
            return if manual {
                Err(Error::Invalid("A backup is in progress"))
            } else {
                Ok(())
            };
        }
        let name = if manual {
            format!("manual-{time}.sqlite")
        } else {
            format!("daily-{day}.sqlite")
        };
        let dir = profile.backups();
        let reader = reader.clone();
        self.work = Some(thread::Builder::new().name("profile-backup".into()).spawn(
            move || {
                fs::create_dir_all(&dir)?;
                let path = dir.join(&name);
                if !manual && path.try_exists()? {
                    let meta = path.symlink_metadata()?;
                    if !meta.is_file() || meta.len() < 100 {
                        return Err(Error::Invalid(
                            "Today's backup path is occupied. Review it or use Backup now",
                        ));
                    }
                    Reader::verify_snapshot(&path).map_err(|_|Error::Invalid(
                        "Today's backup failed verification. Use Back up now to make a new snapshot",
                    ))?;
                    return Ok(format!("Daily snapshot verified · {name}"));
                }
                reader.backup(&path, || false)?;
                if !manual {
                    rotate(&dir)?;
                }
                Ok(format!("Saved {name}"))
            },
        )?);
        self.scheduled = (!manual).then_some(day);
        self.status = "Saving local backup…".into();
        Ok(())
    }
    pub fn poll(&mut self) {
        if self.work.as_ref().is_some_and(|t| t.is_finished()) {
            self.finish();
        }
    }
    fn finish(&mut self) {
        if let Some(thread) = self.work.take() {
            let result = thread
                .join()
                .unwrap_or(Err(Error::Invalid("Backup worker stopped")));
            if let Some(day) = self.scheduled.take() {
                if result.is_ok() {
                    self.daily = Some(day);
                    self.retry_after = None;
                } else {
                    self.retry_after =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
                }
            }
            self.status = result.unwrap_or_else(|e| format!("Backup failed  ·  {e}"));
        }
    }
}
impl Drop for Backups {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
#[test]
fn backup_retention_is_local_and_restore_never_replaces_the_original() -> Result<()> {
    let root = tempfile::tempdir()?;
    let parse =
        |args: &[&str]| Profile::parse(root.path(), args.iter().map(|s| s.to_string()), false);
    for bad in [
        "../target",
        "C:\\z",
        "Con",
        "prn",
        "com4",
        "file.sqlite",
        "",
    ] {
        assert!(parse(&["--profile", bad]).is_err());
    }
    let p = parse(&[])?;
    let mut first = p.open()?;
    let id = first.new_call("One")?;
    let mut service = Backups::new(&p, &first)?;
    fs::create_dir(p.backups())?;
    for i in 0..9 {
        fs::write(p.backups().join(format!("daily-{i}.sqlite")), [])?
    }
    fs::write(p.backups().join("daily-my-own.sqlite"), [])?;
    service.start(true)?;
    service.finish();
    let name = service.status.strip_prefix("Saved ").unwrap().to_owned();
    service.start(false)?;
    service.finish();
    first.rename_call(id, "Two")?;
    assert!(parse(&["--restore", "..\\call.sqlite"]).is_err());
    let copy = parse(&["--restore", &name])?;
    assert_ne!(p.name, copy.name);
    assert_eq!(copy.open()?.calls()?[0].name, "One");
    assert_eq!(first.calls()?[0].name, "Two");
    assert_eq!(fs::read_dir(p.backups())?.count(), KEEP + 2);
    Ok(())
}

#[cfg(test)]
#[test]
fn failed_backup_can_retry_today_without_replacing_any_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let p = Profile::parse(root.path(), std::iter::empty(), false)?;
    let mut db = p.open()?;
    let id = db.new_call("before retry")?;
    let mut service = Backups::new(&p, &db)?;
    fs::create_dir(p.backups())?;
    let day = stamp() / DAY;
    let name = format!("daily-{day}.sqlite");
    let path = p.backups().join(&name);
    let partial = path.with_extension("sqlite.incomplete");
    fs::write(&partial, "abandoned")?;
    fs::write(&path, "conflict")?;
    service.start(false)?;
    service.finish();
    assert!(service.status.starts_with("Backup failed"));
    assert!(service.daily.is_none());
    assert!(service.retry_after.is_some());
    assert_eq!(fs::read_to_string(&path)?, "conflict");
    fs::rename(&path, p.backups().join("moved-by-user"))?;
    db.rename_call(id, "after retry")?;
    service.retry_after = None;
    service.start(false)?;
    service.finish();
    assert!(service.status.starts_with("Saved "), "{}", service.status);
    assert_eq!(fs::read_to_string(&partial)?, "abandoned");
    let restored = Profile::parse(
        root.path(),
        ["--restore".to_string(), name].into_iter(),
        false,
    )?;
    assert_eq!(restored.open()?.calls()?[0].name, "after retry");
    assert_eq!(fs::read_dir(p.backups())?.count(), 3);
    Ok(())
}

#[cfg(test)]
#[test]
fn a_damaged_daily_does_not_claim_success_or_block_manual_recovery() -> Result<()> {
    let root = tempfile::tempdir()?;
    let p = Profile::parse(root.path(), std::iter::empty(), false)?;
    let mut db = p.open()?;
    db.new_call("history")?;
    let mut service = Backups::new(&p, &db)?;
    let dir = p.backups();
    fs::create_dir(&dir)?;
    let today = format!("daily-{}.sqlite", stamp() / DAY);
    let bad = dir.join(&today);
    // Valid database header, then a damaged page in a file far longer
    // than SQLite's 100-byte header.
    db.reader()?.backup(&bad, || false)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&bad)?
        .set_len(4097)?;
    let before = fs::read(&bad)?;
    service.start(false)?;
    service.finish();
    assert!(
        service.status.contains("failed verification"),
        "{}",
        service.status
    );
    assert!(service.daily.is_none());
    assert!(Profile::parse(root.path(), ["--restore".into(), today].into_iter(), false).is_err());
    assert_eq!(fs::read_dir(root.path())?.count(), 1);
    assert_eq!(fs::read(&bad)?, before);
    service.start(true)?;
    service.finish();
    let saved = service.status.strip_prefix("Saved ").unwrap().to_string();
    let recovered = Profile::parse(root.path(), ["--restore".into(), saved].into_iter(), false)?;
    assert_eq!(recovered.open()?.calls()?[0].name, "history");
    assert_eq!(fs::read(&bad)?, before);
    Ok(())
}
