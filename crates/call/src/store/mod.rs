//! Serialized SQLite writer. Only open explicit native files. No default profile.
mod branches;
mod cache;
mod composer;
mod map;
mod observations;
pub use map::{Branches, Node};
pub use observations::{Quest, QuestPlan, SummarySource};
mod profile;
mod revisions;
pub use profile::{CallLocation, CallState, CallSummary, Reader, Setup};
mod summary;
pub use summary::{PendingSummary, SummaryReceipt};
mod turns;
pub use turns::{
    AcceptedInput, Attempt, Attribution, Delivery, Dispatch, DraftInput, InputQueue, Inspection,
    Mode, Offered, PendingStop, Plan, Progress, Provenance, Queued, RecordedEffect,
    ReplayCandidate, Source, SpeechCut,
};
mod portable;
mod search;
pub use branches::{ContextItem, Entry, EntryTarget, Inheritance, QuestState};
pub use portable::{Export, Import};
use rusqlite::{Connection, OptionalExtension, Row, params};
pub use search::{Hit, highlights, match_excerpt};
use std::{fs::OpenOptions, path::Path};

// History of the native file format. Never change an applied migration.
const MIGRATIONS: &[&str] = &[
    include_str!("v3.sql"),
    include_str!("v4.sql"),
    include_str!("v5.sql"),
    include_str!("v6.sql"),
    include_str!("v7.sql"),
    include_str!("v8.sql"),
    include_str!("v9.sql"),
    include_str!("v10.sql"),
    include_str!("v11.sql"),
    include_str!("v12.sql"),
    include_str!("v13.sql"),
    include_str!("v14.sql"),
    include_str!("v15.sql"),
];
const VERSION: i64 = 2 + MIGRATIONS.len() as i64;
#[cfg(test)]
mod upgrades;
pub type Id = i64;
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Io(std::io::Error),
    Invalid(&'static str),
    Cancelled,
    PermissionExpired,
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::Invalid(s) => f.write_str(s),
            Self::Cancelled => f.write_str("cancelled"),
            Self::PermissionExpired => {
                f.write_str("The tool owner changed before this reply was ready")
            }
        }
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}
impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::System => "system",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Line<'a> {
    pub role: Role,
    pub speaker: Option<&'a str>,
    pub name: &'a str,
    pub text: &'a str,
    pub stamp: i64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: Id,
    pub conversation: Id,
    pub parent: Option<Id>,
    pub role: Role,
    pub speaker: Option<String>,
    pub name: String,
    pub text: String,
    pub stamp: i64,
    pub hidden: bool,
    pub original_date: Option<String>,
}
impl Message {
    fn read(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            conversation: r.get("conversation")?,
            parent: r.get("parent")?,
            role: match r.get::<_, String>("role")?.as_str() {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                "system" => Role::System,
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            speaker: r.get("speaker")?,
            name: r.get("name")?,
            text: r.get("body")?,
            stamp: r.get("stamp")?,
            hidden: r.get("hidden")?,
            original_date: r.get("original_date")?,
        })
    }
}
// Hold an exclusive sibling file for the lifetime of the writer. A second
// launch must not run interrupted-turn recovery over a live host.
pub struct Store(Connection, #[allow(dead_code)] Access);

/// Writers always own an exclusive lease. Reader::with_snapshot creates
/// only a private, immutable view backed by a read-only SQLite connection.
enum Access {
    Writer(#[allow(dead_code)] std::fs::File),
    Snapshot,
}
fn lease(path: &Path) -> Result<std::fs::File> {
    let mut name = path.canonicalize()?.into_os_string();
    name.push(".host-lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(name)?;
    file.try_lock()
        .map_err(|_| Error::Invalid("profile is already open"))?;
    Ok(file)
}
impl Store {
    pub fn create(path: &Path) -> Result<Self> {
        OpenOptions::new().write(true).create_new(true).open(path)?;
        let lock = lease(path)?;
        let mut db = Connection::open(path)?;
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.commit()?;
        Self::configure(db, lock)
    }
    pub fn reopen(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if app != 1213093972 || !(2..=VERSION).contains(&version) {
            return Err(Error::Invalid("unknown database or schema"));
        }
        Self::configure(db, lease(path)?)
    }
    fn configure(mut db: Connection, lock: std::fs::File) -> Result<Self> {
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        // One host owns this dev profile. Recovery never requeues an action.
        let tx = db.transaction()?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if !(2..=VERSION).contains(&version) {
            return Err(Error::Invalid("unknown database or schema"));
        }
        for migration in &MIGRATIONS[(version - 2) as usize..] {
            tx.execute_batch(migration)?;
        }
        if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != VERSION {
            return Err(Error::Invalid("Incomplete native schema migration"));
        }
        composer::recover(&tx, None)?;
        turns::recover_display(&tx)?;
        tx.execute_batch(
            "UPDATE turn SET stopped=1 WHERE id IN (
              SELECT turn FROM request WHERE state='running' UNION
              SELECT q.turn FROM request q JOIN effect e ON e.request=q.id WHERE e.state IN ('dispatched','proposed'));
            UPDATE request SET state='interrupted' WHERE state='running';
            UPDATE summary_request SET state='interrupted' WHERE state='running';
          UPDATE effect SET state='unknown' WHERE state='dispatched';
          UPDATE effect SET state='skipped' WHERE state='proposed';",
        )?;
        tx.commit()?;
        // A live owner retries failed journals between polls. SQLite's
        // multi-second busy sleep would stall Stop and the audio feeder.
        db.busy_timeout(std::time::Duration::ZERO)?;
        Ok(Self(db, Access::Writer(lock)))
    }
    pub fn new_call(&mut self, title: &str) -> Result<Id> {
        Ok(self.0.query_row(
            "INSERT INTO conversation(title) VALUES(?) RETURNING id",
            [title],
            |r| r.get(0),
        )?)
    }
    pub fn selected(&self, call: Id) -> Result<Option<Id>> {
        Ok(self.0.query_row(
            "SELECT selected FROM conversation WHERE id=?",
            [call],
            |r| r.get(0),
        )?)
    }
    pub fn message(&self, id: Id) -> Result<Message> {
        get(&self.0, id)
    }
    pub fn select(&mut self, call: Id, id: Id) -> Result<()> {
        select(&self.0, call, Some(id))
    }
    pub fn append(&mut self, call: Id, line: Line<'_>) -> Result<Id> {
        let parent = self.selected(call)?;
        let tx = self.0.transaction()?;
        let id = insert(&tx, call, parent, &line)?;
        select(&tx, call, Some(id))?;
        tx.commit()?;
        Ok(id)
    }
    pub fn alternative(
        &mut self,
        original: Id,
        line: Line<'_>,
        copy_attachments: bool,
    ) -> Result<Id> {
        let old = self.message(original)?;
        if old.role != line.role {
            return Err(Error::Invalid("swipe role mismatch"));
        }
        let tx = self.0.transaction()?;
        let id = insert(&tx, old.conversation, old.parent, &line)?;
        if copy_attachments && old.role == Role::User {
            tx.execute(
                "INSERT INTO attached SELECT ?,attachment FROM attached WHERE message=?",
                params![id, original],
            )?;
        }
        select(&tx, old.conversation, Some(id))?;
        tx.commit()?;
        Ok(id)
    }
    pub fn edit(&mut self, id: Id, text: &str) -> Result<()> {
        changed(
            self.0
                .execute("UPDATE message SET body=? WHERE id=?", params![text, id])?,
        )
    }
    pub fn hide(&mut self, id: Id, hidden: bool) -> Result<()> {
        changed(self.0.execute(
            "UPDATE message SET hidden=? WHERE id=?",
            params![hidden, id],
        )?)
    }
    pub fn attach(&mut self, id: Id, mime: &str, bytes: &[u8]) -> Result<Id> {
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO attachment(mime,bytes) VALUES(?,?)",
            params![mime, bytes],
        )?;
        let blob = tx.last_insert_rowid();
        tx.execute("INSERT INTO attached VALUES(?,?)", [id, blob])?;
        tx.commit()?;
        Ok(blob)
    }
    pub fn attachment_info(&self, call: Id, message: Id) -> Result<Vec<(Id, String, u32)>> {
        Ok(self.0.prepare_cached("SELECT f.id,f.mime,length(f.bytes) FROM attached a JOIN attachment f ON f.id=a.attachment JOIN message m ON m.id=a.message WHERE m.id=? AND m.conversation=? ORDER BY f.id")?
            .query_map(params![message,call],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn read_attached_image(&self, call: Id, message: Id, attachment: Id) -> Result<Vec<u8>> {
        Ok(self.0.query_row("SELECT f.bytes FROM attached a JOIN attachment f ON f.id=a.attachment JOIN message m ON m.id=a.message WHERE m.id=? AND m.conversation=? AND f.id=? AND f.mime LIKE 'image/%' AND length(f.bytes)<=16777216",params![message,call,attachment], |r|r.get(0))?)
    }
    pub fn attachments(&self, id: Id) -> Result<Vec<Id>> {
        Ok(self
            .0
            .prepare("SELECT attachment FROM attached WHERE message=? ORDER BY attachment")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn swipes(&self, id: Id) -> Result<Vec<Id>> {
        // Swiping should never load the text, tool arguments or attachments
        // of the alternatives. IS also matches siblings at the root.
        let rows = self
            .0
            .prepare_cached(
                "SELECT b.id FROM message a JOIN message b ON b.conversation=a.conversation
                AND b.parent IS a.parent AND b.role=a.role
                WHERE a.id=? ORDER BY b.id",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            return Err(Error::Invalid("Message no longer exists"));
        }
        Ok(rows)
    }
    /// Exact path only. A history limit bounds the walk itself.
    pub fn path(&self, tip: Id, limit: usize) -> Result<Vec<Message>> {
        path(&self.0, tip, limit)
    }
    /// The visible deck can extend below the selected message. Rendering
    /// a later pair must never move the branch point used for generation.
    pub fn deck(&self, call: Id) -> Result<Vec<Pair>> {
        let Some(id) = self.selected(call)? else {
            return Ok(vec![]);
        };
        let mut user = None;
        let mut pairs = vec![];
        // Pair navigation needs IDs only, even for a long imported transcript.
        let tip = leaf(&self.0, call, id)?;
        let mut stmt = self.0.prepare_cached(
            "WITH RECURSIVE branch(id,parent,role) AS (
                SELECT id,parent,role FROM message WHERE id=?
                UNION ALL
                SELECT m.id,m.parent,m.role FROM branch b JOIN message m ON m.id=b.parent
            ) SELECT id,role='user' FROM branch WHERE role<>'system' ORDER BY id",
        )?;
        let mut rows = stmt.query([tip])?;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            if row.get::<_, bool>(1)? {
                user = Some(id);
            } else {
                pairs.push(Pair {
                    user,
                    assistant: id,
                });
            }
        }
        Ok(pairs)
    }
    pub fn follow(&mut self, id: Id) -> Result<Id> {
        let m = self.message(id)?;
        let tip = leaf(&self.0, m.conversation, id)?;
        self.select(m.conversation, tip)?;
        Ok(tip)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub user: Option<Id>,
    pub assistant: Id,
}

fn changed(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(Error::Invalid("record missing or stale"))
    }
}
fn select(db: &Connection, call: Id, id: Option<Id>) -> Result<()> {
    changed(db.execute(
        "UPDATE conversation SET selected=? WHERE id=?",
        params![id, call],
    )?)
}
fn get(db: &Connection, id: Id) -> Result<Message> {
    Ok(db.query_row("SELECT * FROM message WHERE id=?", [id], Message::read)?)
}
fn insert(db: &Connection, call: Id, parent: Option<Id>, line: &Line<'_>) -> Result<Id> {
    Ok(db.query_row(
        "INSERT INTO message(conversation,parent,role,speaker,name,body,stamp)
        VALUES(?,?,?,?,?,?,?) RETURNING id",
        params![
            call,
            parent,
            line.role.label(),
            line.speaker,
            line.name,
            line.text,
            line.stamp
        ],
        |r| r.get(0),
    )?)
}
fn path(db: &Connection, tip: Id, limit: usize) -> Result<Vec<Message>> {
    if limit == 0 {
        return Ok(vec![]);
    }
    // Only IDs are in the recursive queue. The parent-before-child invariant
    // permits reversing the bounded tip-first result without a timestamp sort.
    let mut stmt = db.prepare_cached(
        "WITH RECURSIVE branch(id,parent) AS (
            SELECT id,parent FROM message WHERE id=?
            UNION ALL
            SELECT m.id,m.parent FROM branch b JOIN message m ON m.id=b.parent LIMIT ?
        ) SELECT m.* FROM branch b CROSS JOIN message m ON m.id=b.id ORDER BY b.id DESC",
    )?;
    let mut result = stmt
        .query_map(
            params![tip, i64::try_from(limit).unwrap_or(i64::MAX)],
            Message::read,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if result.is_empty() {
        return Err(Error::Invalid("missing tip"));
    }
    result.reverse();
    Ok(result)
}
fn leaf(db: &Connection, call: Id, cursor: Id) -> Result<Id> {
    Ok(db.prepare_cached(
        "WITH RECURSIVE descent(id) AS (
            SELECT ?1 UNION ALL
            SELECT (SELECT id FROM message WHERE conversation=?2 AND parent=d.id ORDER BY import_alternate,stamp DESC,id LIMIT 1)
            FROM descent d WHERE d.id IS NOT NULL
        ) SELECT max(id) FROM descent")?.query_row([cursor,call],|r|r.get(0))?)
}
