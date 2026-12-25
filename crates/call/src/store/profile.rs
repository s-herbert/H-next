//! Persistent desktop state. Restore is always a new profile, never an
//! overwrite. Keep OS credentials, activations and local PCM out of backups.
use super::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

#[derive(Clone, Debug)]
pub struct CallSummary {
    pub id: Id,
    pub name: String,
    pub parent: Option<Id>,
    pub selected: Option<Id>,
    pub count: i64,
    pub active: Option<Id>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CallState {
    pub draft: String,
    pub variables: BTreeMap<String, String>,
    pub tags: BTreeSet<String>,
    pub expiry: u32,
}
#[derive(Debug, Clone)]
pub struct Setup {
    pub plan: Plan,
    pub preset: Id,
    pub retired: bool,
    pub name: String,
}
fn decode<T: DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|_| Error::Invalid("Unreadable profile setting"))
}
fn encode<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Error::Invalid("Invalid profile setting"))
}
fn title(name: &str) -> Result<&str> {
    let value = name.trim();
    if value.is_empty() || value.chars().count() > 160 || value.chars().any(char::is_control) {
        return Err(Error::Invalid("Enter a title between 1 and 160 characters"));
    }
    Ok(value)
}
/// The open conversation needs neither a message count nor every other title.
pub struct CallLocation {
    pub name: String,
    pub parent: Option<Id>,
    pub selected: Option<Id>,
}
impl Store {
    pub fn resume_call(&self) -> Result<Option<Id>> {
        let prior = self.preference::<Id>("active_call")?;
        let id: Option<Id> = if let Some(prior) = prior {
            // A reviewed pause/end can commit just before the window
            // switches back to the parent. Resolve the parent's current
            // active child instead of reviving a stale saved child ID.
            self.0
                .query_row(
                    "SELECT coalesce(s.main,c.id) FROM conversation c
                     LEFT JOIN sidequest s ON s.child=c.id WHERE c.id=?",
                    [prior],
                    |row| row.get(0),
                )
                .optional()?
        } else {
            None
        };
        let id = if id.is_some() {
            id
        } else {
            self.0
                .query_row(
                    "SELECT c.id FROM conversation c
                WHERE NOT EXISTS(SELECT 1 FROM sidequest s WHERE s.child=c.id)
                ORDER BY c.id DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?
        };
        id.map(|id| self.enter(id)).transpose()
    }
    pub fn locate(&self, call: Id) -> Result<CallLocation> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT c.title,s.main,c.selected FROM conversation c
            LEFT JOIN sidequest s ON s.child=c.id WHERE c.id=?",
            )?
            .query_row([call], |r| {
                Ok(CallLocation {
                    name: r.get(0)?,
                    parent: r.get(1)?,
                    selected: r.get(2)?,
                })
            })?)
    }

    pub fn playlist(&self, call: Id, slot: usize) -> Result<crate::media::Playlist> {
        let raw: Option<String> = self
            .0
            .query_row(
                "SELECT playlist FROM player WHERE conversation=? AND slot=?",
                params![call, slot as i64],
                |r| r.get(0),
            )
            .optional()?;
        let list: crate::media::Playlist =
            raw.as_deref().map(decode).transpose()?.unwrap_or_default();
        list.validate()?;
        Ok(list)
    }
    pub fn save_playlist(
        &mut self,
        call: Id,
        slot: usize,
        list: &crate::media::Playlist,
    ) -> Result<()> {
        list.validate()?;
        self.0.execute("INSERT INTO player SELECT ?1,?2,?3 WHERE EXISTS (SELECT 1 FROM conversation WHERE id=?1) ON CONFLICT(conversation,slot) DO UPDATE SET playlist=excluded.playlist WHERE playlist<>excluded.playlist",
            params![call,slot as i64,encode(list)?])?;
        Ok(())
    }
    /// Identities for core tools occupy the low range. Never reuse an
    /// activation after a normal restart, including across disable/reload.
    pub fn next_activation(&mut self) -> Result<u64> {
        let id: i64 = self.0.query_row(
            "INSERT INTO preference VALUES('plugin_generation','1024')
            ON CONFLICT(key) DO UPDATE SET value=CAST(CAST(value AS INTEGER)+1 AS TEXT)
            RETURNING CAST(value AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        if !(1024..i64::MAX).contains(&id) {
            return Err(Error::Invalid("Invalid activation counter"));
        }
        Ok(id as u64)
    }
    pub fn preference<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.0
            .query_row("SELECT value FROM preference WHERE key=?", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map(|s| decode(&s))
            .transpose()
    }
    const SAVE_PREFERENCE: &'static str = "INSERT INTO preference VALUES(?,?)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value";
    pub fn prefer<T: Serialize>(&mut self, key: &str, value: &T) -> Result<()> {
        self.0
            .execute(Self::SAVE_PREFERENCE, params![key, encode(value)?])?;
        Ok(())
    }
    /// Publish a changed list and forget one owned setting in the same commit.
    pub fn prefer_and_forget<T: Serialize>(
        &mut self,
        key: &str,
        value: &T,
        forget: &str,
    ) -> Result<()> {
        if key == forget {
            return Err(Error::Invalid("Cannot save and delete the same setting"));
        }
        let value = encode(value)?;
        let tx = self.0.transaction()?;
        tx.execute(Self::SAVE_PREFERENCE, params![key, value])?;
        tx.execute("DELETE FROM preference WHERE key=?", [forget])?;
        tx.commit()?;
        Ok(())
    }
    pub fn calls(&self) -> Result<Vec<CallSummary>> {
        let mut stmt=self.0.prepare("SELECT c.id,c.title,s.main,c.selected,(SELECT count(*) FROM message WHERE conversation=c.id),a.child
            FROM conversation c LEFT JOIN sidequest s ON c.id=s.child LEFT JOIN sidequest a ON a.main=c.id AND a.status='active' ORDER BY c.id DESC")?;
        Ok(stmt
            .query_map([], |r| {
                Ok(CallSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent: r.get(2)?,
                    selected: r.get(3)?,
                    count: r.get(4)?,
                    active: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn rename_call(&mut self, id: Id, name: &str) -> Result<()> {
        changed(self.0.execute(
            "UPDATE conversation SET title=? WHERE id=?",
            params![title(name)?, id],
        )?)
    }
    pub fn delete_call(&mut self, main: Id, delete_children: bool) -> Result<()> {
        let tx = self.0.transaction()?;
        let count: i64 =
            tx.query_row("SELECT count(*) FROM sidequest WHERE main=?", [main], |r| {
                r.get(0)
            })?;
        if count > 0 && !delete_children {
            return Err(Error::Invalid("Confirm deleting all sidequests"));
        }
        tx.execute(
            "DELETE FROM conversation WHERE id IN (SELECT child FROM sidequest WHERE main=?)",
            [main],
        )?;
        changed(tx.execute("DELETE FROM conversation WHERE id=?", [main])?)?;
        tx.commit()?;
        Ok(())
    }
    pub fn call_state(&self, id: Id) -> Result<CallState> {
        let state = self
            .0
            .query_row(
                "SELECT draft,variables,tags,expiry FROM call_state WHERE conversation=?",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, u32>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((draft, variables, tags, expiry)) = state {
            Ok(CallState {
                draft,
                variables: decode(&variables)?,
                tags: decode(&tags)?,
                expiry,
            })
        } else {
            Ok(CallState::default())
        }
    }
    pub fn save_call_state(&mut self, id: Id, state: &CallState) -> Result<()> {
        self.0.execute("INSERT INTO call_state VALUES(?,?,?,?,?) ON CONFLICT(conversation) DO UPDATE SET
            draft=excluded.draft,variables=excluded.variables,tags=excluded.tags,expiry=excluded.expiry",
            params![id,state.draft,encode(&state.variables)?,encode(&state.tags)?,state.expiry])?;
        Ok(())
    }
    pub fn save_composer(&mut self, id: Id, draft: &str) -> Result<()> {
        self.0.execute("INSERT INTO call_state(conversation,draft) VALUES(?,?) ON CONFLICT(conversation) DO UPDATE SET draft=excluded.draft WHERE draft<>excluded.draft",
            params![id,draft])?;
        Ok(())
    }
    pub fn setup(&self, call: Id) -> Result<Option<Setup>> {
        let mut stmt=self.0.prepare("SELECT b.revision,b.route,b.speaker,b.display,p.id,p.name,p.removed FROM binding b
            JOIN revision r ON b.revision=r.id JOIN preset p ON r.preset=p.id WHERE b.conversation=?")?;
        let mut rows = stmt.query([call])?;
        let Some(r) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(Setup {
            plan: Plan {
                revision: r.get(0)?,
                route: decode(&r.get::<_, String>(1)?)?,
                speaker: r.get(2)?,
                display: r.get(3)?,
            },
            preset: r.get(4)?,
            name: r.get(5)?,
            retired: r.get(6)?,
        }))
    }
    pub fn presets(&self) -> Result<Vec<(Id, String, Id)>> {
        let mut stmt=self.0.prepare("SELECT p.id,p.name,r.id FROM preset p JOIN revision r ON r.id=(SELECT id FROM revision WHERE preset=p.id ORDER BY id DESC LIMIT 1) WHERE NOT p.removed ORDER BY p.name,p.id")?;
        Ok(stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn rename_preset(&mut self, id: Id, name: &str) -> Result<()> {
        changed(self.0.execute(
            "UPDATE preset SET name=? WHERE id=? AND NOT removed",
            params![title(name)?, id],
        )?)
    }
    /// Take a path-only read handle. The worker opens its own read-only
    /// SQLite connection. No writer lease or database connection escapes.
    pub fn reader(&self) -> Result<Reader> {
        self.0
            .path()
            .map(|p| Reader(PathBuf::from(p)))
            .ok_or(Error::Invalid("Missing profile path"))
    }
}
#[derive(Clone)]
pub struct Reader(PathBuf);
impl Reader {
    /// Keep long, cancellable queries off the writer. Progress callbacks
    /// interrupt even a query that has not yielded its first row yet.
    pub(super) fn snapshot<T>(
        &self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        read: impl FnOnce(&Connection, &dyn Fn() -> bool) -> Result<T>,
    ) -> Result<T> {
        self.with_snapshot(cancel, |view, cancelled| read(&view.0, cancelled))
    }
    /// Share the same context, template, visibility and history logic as
    /// Send. Never open the writer, run migrations or claim its lock.
    pub(super) fn with_snapshot<T>(
        &self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        read: impl FnOnce(&Store, &dyn Fn() -> bool) -> Result<T>,
    ) -> Result<T> {
        use std::sync::atomic::Ordering;
        let cancelled = || cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let mut db =
            Connection::open_with_flags(&self.0, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let flag = cancel.clone();
        db.progress_handler(4_000, Some(move || flag.load(Ordering::Acquire)))?;
        db.execute_batch("PRAGMA query_only=ON; BEGIN")?;
        // The connection closes with this scope and releases the read
        // transaction, including on cancellation or error.
        let view = Store(db, Access::Snapshot);
        let result = read(&view, &cancelled);
        if cancelled() {
            return Err(Error::Cancelled);
        }
        result
    }
    pub fn backup(&self, dest: &Path, cancel: impl Fn() -> bool) -> Result<()> {
        copy(&self.0, dest, cancel, false)
    }
    /// Check a previously published snapshot in place without writing a
    /// WAL, issuing recovery commands or acquiring a live profile lease.
    pub fn verify_snapshot(path: &Path) -> Result<()> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("BEGIN")?;
        validate_contents(&db)
    }
    pub fn restore(source: &Path, fresh: &Path) -> Result<()> {
        copy(source, fresh, || false, true)
    }
}
fn validate_contents(db: &Connection) -> Result<()> {
    let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if app != 1213093972 || !(2..=super::VERSION).contains(&version) {
        return Err(Error::Invalid("Unknown H-next database version"));
    }
    let check: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" || db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(Error::Invalid("Database integrity check failed"));
    }
    let indexed: bool = db.query_row(
        "SELECT NOT EXISTS(
        SELECT 1 FROM message m LEFT JOIN search f ON m.id=f.rowid
        WHERE CASE WHEN m.hidden OR m.body='' THEN f.rowid IS NOT NULL ELSE f.body IS NOT m.body END
        UNION ALL SELECT 1 FROM search f LEFT JOIN message m ON m.id=f.rowid WHERE m.id IS NULL)",
        [],
        |r| r.get(0),
    )?;
    if !indexed {
        return Err(Error::Invalid(
            "Search index inconsistent with conversation data",
        ));
    }
    Ok(())
}
/// Preserve authored pronunciation and synthesis settings. An old or
/// future field must never reauthorize an input device or external service.
fn restore_preferences(target: &Connection) -> Result<()> {
    use serde_json::Value;
    let settings: Option<String> = target
        .query_row(
            "SELECT value FROM preference WHERE key='voice'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    target.execute(
        "DELETE FROM preference WHERE key NOT IN
         ('active_call','presentation','mix','text_rules','blocked_tools','muted','caption_hidden')
         AND key NOT GLOB 'summary/[0-9]*/entry' AND key NOT GLOB 'summary/[0-9]*/return'",
        [],
    )?;
    if let Some(raw) = settings
        && let Ok(Value::Object(mut voice)) = serde_json::from_str(&raw)
    {
        voice.retain(|key, v| match key.as_str() {
            "aliases" | "voice" | "model" | "hint" => v.is_string(),
            "cache" | "streaming" | "boost" => v.is_boolean(),
            "stability" | "similarity" | "style" => {
                v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n))
            }
            "break_ms" => v.as_u64().is_some_and(|n| n <= 2000),
            _ => false,
        });
        for mode in ["enabled", "autoplay", "dictation"] {
            voice.insert(mode.into(), Value::Bool(false));
        }
        target.execute(
            "INSERT INTO preference VALUES('voice',?)",
            [encode(&voice)?],
        )?;
    }
    Ok(())
}
fn copy(source: &Path, dest: &Path, cancel: impl Fn() -> bool, recover: bool) -> Result<()> {
    use rusqlite::backup::{Backup, StepResult};
    if source == dest || dest.try_exists()? {
        return Err(Error::Invalid("Choose a new backup or restore file"));
    }
    let src = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // A terminated process can leave a candidate. Never reuse it or
    // block a retry until tomorrow. Only the hard link below publishes
    // verified contents, with the original destination still protected.
    let candidate = tempfile::Builder::new()
        .prefix(".h-next-snapshot-")
        .suffix(".incomplete")
        .tempfile_in(
            dest.parent()
                .ok_or(Error::Invalid("Missing backup directory"))?,
        )?
        .into_temp_path();
    let temp: &Path = candidate.as_ref();
    let result = (|| -> Result<()> {
        let mut target = Connection::open(temp)?;
        src.execute_batch("BEGIN")?;
        let app: i64 = src.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if app != 1213093972 {
            return Err(Error::Invalid("Not an H-next database"));
        }
        {
            let backup = Backup::new(&src, &mut target)?;
            loop {
                if cancel() {
                    return Err(Error::Cancelled);
                }
                match backup.step(128)? {
                    StepResult::Done => break,
                    StepResult::More => (),
                    _ => return Err(Error::Invalid("Backup busy, try again")),
                }
            }
        }
        src.execute_batch("COMMIT")?;
        target.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA secure_delete=ON;")?;
        if target.table_exists(None, "speech_cache")? {
            target.execute("DELETE FROM speech_cache", [])?;
            target.execute_batch("VACUUM")?;
        }
        if recover && target.table_exists(None, "preference")? {
            // Restoring private history never opts this new profile into
            // cloud speech, IO devices or previously enabled packages.
            restore_preferences(&target)?;
        }
        validate_contents(&target)?;
        // FTS5 exposes the full inverted-index check as a write command.
        // Run it only on our private copy, before publication.
        target.execute("INSERT INTO search(search) VALUES('integrity-check')", [])?;
        drop(target);
        if cancel() {
            return Err(Error::Cancelled);
        }
        OpenOptions::new().write(true).open(temp)?.sync_all()?;
        // No replace even if a second process chose the name mid-copy.
        fs::hard_link(temp, dest)?;
        Ok(())
    })();
    drop(candidate);
    result
}
