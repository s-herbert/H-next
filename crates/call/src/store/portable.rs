//! Portable chat boundary. Never interpret imported text as actions or setup.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Deserialize)]
struct Entry {
    name: Option<String>,
    mes: String,
    is_user: bool,
    #[serde(default)]
    is_system: bool,
    send_date: Option<Value>,
    #[serde(default)]
    swipes: Vec<String>,
    swipe_id: Option<usize>,
    swipe_info: Option<Vec<Option<Info>>>,
}
#[derive(Deserialize)]
struct Info {
    send_date: Option<Value>,
}

pub struct Import {
    entries: Vec<Entry>,
    user: Option<String>,
    author: Option<String>,
}
#[derive(Debug)]
pub struct Export {
    /// Review the report before writing or sharing the returned text.
    pub jsonl: String,
    pub rows: usize,
    pub hidden: usize,
    pub omitted_messages: usize,
    pub attachments: usize,
    pub steers: usize,
    pub actions: usize,
    pub checkpoints: usize,
}

fn participant(s: Option<&str>) -> Option<&str> {
    s.filter(|v| !v.trim().is_empty() && *v != "unused")
}

impl Entry {
    fn speaker<'a>(
        &'a self,
        user: Option<&'a str>,
        author: Option<&'a str>,
    ) -> Result<(Role, &'a str)> {
        // In SillyTavern, /hide sets is_system even on a user message.
        // Never promote an imported note to a live system instruction.
        let (role, fallback) = if self.is_user {
            (Role::User, user)
        } else if self.is_system {
            (Role::System, Some("System"))
        } else {
            (Role::Assistant, author)
        };
        let name = participant(self.name.as_deref())
            .or(fallback)
            .ok_or(Error::Invalid("missing speaker"))?;
        Ok((role, name))
    }
    fn date(&self, index: usize, selected: bool) -> Option<&Value> {
        let info = self
            .swipe_info
            .as_ref()
            .and_then(|v| v.get(index)?.as_ref()?.send_date.as_ref())
            .filter(|v| v.is_string() || v.is_number());
        // A selected row can be newer than swipe_info after an edit.
        if selected {
            self.send_date.as_ref().or(info)
        } else {
            info.or(self.send_date.as_ref())
        }
    }
}

impl Import {
    /// Parse and check the entire file before acquiring the writer.
    pub fn parse(data: &str, mut cancelled: impl FnMut() -> bool) -> Result<Self> {
        let mut entries = vec![];
        let mut header = Value::Null;
        for (n, line) in data
            .trim_start_matches('\u{feff}')
            .lines()
            .filter(|l| !l.trim().is_empty())
            .enumerate()
        {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let entry: Entry = if n == 0 {
                let row: Value =
                    serde_json::from_str(line).map_err(|_| Error::Invalid("invalid JSONL"))?;
                if row.get("mes").is_none()
                    && ["user_name", "character_name", "chat_metadata"]
                        .iter()
                        .any(|k| row.get(k).is_some())
                {
                    header = row;
                    continue;
                }
                serde_json::from_value(row)
            } else {
                serde_json::from_str(line)
            }
            .map_err(|_| Error::Invalid("invalid chat message"))?;
            if entry.swipe_id.unwrap_or(0) >= entry.swipes.len().max(1)
                || entry
                    .send_date
                    .as_ref()
                    .is_some_and(|d| !d.is_string() && !d.is_number())
            {
                return Err(Error::Invalid("invalid chat metadata"));
            }
            entries.push(entry);
        }
        if entries.is_empty() {
            return Err(Error::Invalid("no chat messages"));
        }
        let infer = |field: &str, user: bool| {
            participant(header.get(field).and_then(Value::as_str))
                .or_else(|| {
                    entries
                        .iter()
                        .filter(|e| e.is_user == user && !e.is_system)
                        .find_map(|e| participant(e.name.as_deref()))
                })
                .map(str::to_owned)
        };
        let author = infer("character_name", false);
        let user = infer("user_name", true);
        for e in &entries {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            e.speaker(user.as_deref(), author.as_deref())?;
        }
        Ok(Self {
            entries,
            author,
            user,
        })
    }

    pub fn hidden_rows(&self) -> usize {
        self.entries.iter().filter(|e| e.is_system).count()
    }
}

impl Store {
    pub fn import_chat(&mut self, data: &str, mut cancelled: impl FnMut() -> bool) -> Result<Id> {
        let file = Import::parse(data, &mut cancelled)?;
        self.commit_import(file, cancelled)
    }

    pub fn commit_import(
        &mut self,
        file: Import,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Id> {
        let Import {
            entries,
            author,
            user,
        } = file;
        let tx = self.0.transaction()?;
        let title: String = author
            .as_deref()
            .unwrap_or("Imported chat")
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        tx.execute("INSERT INTO conversation(title) VALUES(?)", [title])?;
        let call = tx.last_insert_rowid();
        let mut parent = None;
        let mut insert = tx.prepare(
            "INSERT INTO message(conversation,parent,role,name,body,stamp,original_date,hidden,import_alternate)
             VALUES(?1,?2,?3,?4,?5,
               CASE WHEN typeof(?6)='integer' THEN ?6
               WHEN ?6 GLOB '????-??-??[T ]*' THEN coalesce(CAST(round(unixepoch(?6,'subsec')*1000) AS INTEGER),0)
               ELSE 0 END,?7,?8,?9)"
        )?;
        for e in entries {
            let (role, name) = e.speaker(user.as_deref(), author.as_deref())?;
            let selected = e
                .swipe_id
                .or_else(|| e.swipes.iter().position(|s| *s == e.mes))
                .unwrap_or(0);
            let mut current = None;
            for j in 0..e.swipes.len().max(1) {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                let text = if j == selected { &e.mes } else { &e.swipes[j] };
                let date = e.date(j, j == selected).unwrap_or(&Value::Null);
                let when = match date {
                    Value::String(s) => rusqlite::types::ValueRef::Text(s.as_bytes()),
                    _ => date.as_i64().map_or(
                        rusqlite::types::ValueRef::Null,
                        rusqlite::types::ValueRef::Integer,
                    ),
                };
                let id = insert.insert(params![
                    call,
                    parent,
                    role.label(),
                    name,
                    text,
                    when,
                    date.to_string(),
                    e.is_system,
                    j != selected
                ])?;
                if j == selected {
                    current = Some(id);
                }
            }
            parent = current;
        }
        drop(insert);
        select(&tx, call, parent)?;
        if cancelled() {
            return Err(Error::Cancelled);
        }
        tx.commit()?;
        Ok(call)
    }

    pub fn export_chat(&self, call: Id) -> Result<Export> {
        self.export_cancellable(call, || false)
    }
    pub fn export_cancellable(&self, call: Id, cancel: impl Fn() -> bool) -> Result<Export> {
        export(&self.0, call, &cancel)
    }
}
impl Reader {
    pub fn export(&self, call: Id, cancel: Arc<AtomicBool>) -> Result<Export> {
        self.snapshot(cancel, |db, check| export(db, call, check))
    }
}

// Iterate the matching sibling IDs in order. A selected path never visits
// the same sibling set twice. Do not materialize or sort message bodies.
const PORTABLE: &str = "
WITH RECURSIVE branch(id,parent) AS (
  SELECT m.id,m.parent FROM conversation c JOIN message m ON m.id=c.selected WHERE c.id=?1
  UNION ALL SELECT p.id,p.parent FROM branch b JOIN message p ON p.id=b.parent
), peers(anchor,id) AS MATERIALIZED (
  SELECT m.id,o.id FROM branch b CROSS JOIN message m ON m.id=b.id
  CROSS JOIN message o ON o.conversation=?1 AND o.parent IS m.parent AND o.role=m.role
    AND o.name=m.name AND o.speaker IS m.speaker
  WHERE NOT m.hidden AND NOT o.hidden ORDER BY m.id,o.id
)
SELECT p.anchor,o.id,o.body,o.original_date,o.stamp,o.name,o.role,s.summary
FROM peers p CROSS JOIN message o ON o.id=p.id
LEFT JOIN sidequest s ON s.anchor=o.id AND o.id=p.anchor
ORDER BY p.anchor,p.id";

struct PortableLine {
    name: String,
    role: String,
    summary: Option<String>,
    index: usize,
    swipes: Vec<String>,
    info: Vec<Value>,
}
impl PortableLine {
    fn write(self, out: &mut Vec<u8>, report: &mut Export) -> Result<()> {
        #[derive(Serialize)]
        struct Line<'a> {
            name: &'a str,
            is_user: bool,
            is_system: bool,
            mes: &'a str,
            extra: Value,
            send_date: &'a Value,
            #[serde(skip_serializing_if = "Option::is_none")]
            swipe_id: Option<usize>,
            #[serde(skip_serializing_if = "Option::is_none")]
            swipes: Option<&'a [String]>,
            #[serde(skip_serializing_if = "Option::is_none")]
            swipe_info: Option<&'a [Value]>,
        }
        let multiple = self.swipes.len() > 1;
        let row = Line {
            name: &self.name,
            is_user: self.role == "user",
            is_system: self.role == "system",
            mes: &self.swipes[self.index],
            extra: json!({}),
            send_date: &self.info[self.index]["send_date"],
            swipe_id: multiple.then_some(self.index),
            swipes: multiple.then_some(&self.swipes),
            swipe_info: multiple.then_some(&self.info),
        };
        out.push(b'\n');
        serde_json::to_writer(&mut *out, &row).map_err(|_| Error::Invalid("cannot write chat"))?;
        report.rows += 1;
        if let Some(text) = self.summary {
            out.push(b'\n');
            serde_json::to_writer(
                out,
                &json!({"mes":text,"name":"System","is_user":false,"is_system":true,"extra":{}}),
            )
            .map_err(|_| Error::Invalid("cannot write summary"))?;
            report.checkpoints += 1;
            report.rows += 1;
        }
        Ok(())
    }
}

fn export(db: &Connection, call: Id, cancel: &dyn Fn() -> bool) -> Result<Export> {
    if cancel() {
        return Err(Error::Cancelled);
    }
    let mut stmt = db.prepare_cached(PORTABLE)?;
    let mut cursor = stmt.query([call])?;
    let mut report = Export {
        jsonl: String::new(),
        rows: 0,
        hidden: 0,
        omitted_messages: 0,
        attachments: 0,
        steers: 0,
        actions: 0,
        checkpoints: 0,
    };
    let mut out = Vec::new();
    let (mut user, mut author) = (None, None);
    let mut row: Option<PortableLine> = None;
    let mut current = None;
    let mut included = 0i64;
    while let Some(raw) = cursor.next()? {
        if cancel() {
            return Err(Error::Cancelled);
        }
        let anchor: Id = raw.get(0)?;
        if current != Some(anchor) {
            if let Some(line) = row.take() {
                line.write(&mut out, &mut report)?;
            }
            let name: String = raw.get(5)?;
            let role: String = raw.get(6)?;
            if role == "user" && user.is_none() {
                user = Some(name.clone());
            }
            if role == "assistant" && author.is_none() {
                author = Some(name.clone());
            }
            row = Some(PortableLine {
                name,
                role,
                summary: None,
                index: 0,
                swipes: vec![],
                info: vec![],
            });
            current = Some(anchor);
        }
        let line = row.as_mut().unwrap();
        if raw.get::<_, Id>(1)? == anchor {
            line.index = line.swipes.len();
            line.summary = raw.get(7)?;
        }
        let stamp: i64 = raw.get(4)?;
        let date = raw
            .get::<_, Option<String>>(3)?
            .as_ref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or_else(|| json!(stamp));
        line.swipes.push(raw.get(2)?);
        line.info.push(json!({"send_date":date,"extra":{}}));
        included += 1;
    }
    let Some(last) = row else {
        return Err(Error::Invalid("no visible messages"));
    };
    last.write(&mut out, &mut report)?;
    if cancel() {
        return Err(Error::Cancelled);
    }
    let header = json!({"user_name":user.as_deref().unwrap_or("unused"),"character_name":author.as_deref().unwrap_or("unused"),"chat_metadata":{}});
    report.jsonl = String::from_utf8(out).map_err(|_| Error::Invalid("cannot write chat"))?;
    report.jsonl.insert_str(0, &header.to_string());
    (report.hidden,report.omitted_messages,report.attachments)=db.query_row(
        "SELECT sum(hidden),count(*)-sum(hidden)-?2,
            (SELECT count(*) FROM message m JOIN attached a ON m.id=a.message WHERE m.conversation=?1)
         FROM message WHERE conversation=?1",
        params![call,included], |r|Ok((r.get::<_,i64>(0)? as usize,r.get::<_,i64>(1)? as usize,r.get::<_,i64>(2)? as usize)))?;
    let files: usize;
    (report.steers,report.actions,files)=db.query_row(
        "SELECT count(q.steer),
            coalesce(sum((SELECT count(*) FROM effect e WHERE e.request=q.id AND e.name<>'speak')),0),
            coalesce(sum((SELECT count(*) FROM steer_file f WHERE f.request=q.id)),0)
         FROM message m JOIN turn t ON t.reply=m.id JOIN request q ON q.turn=t.id WHERE m.conversation=?",
        [call],|r|Ok((r.get::<_,i64>(0)? as usize,r.get::<_,i64>(1)? as usize,r.get::<_,i64>(2)? as usize)))?;
    report.attachments += files;
    Ok(report)
}
