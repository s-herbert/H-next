use super::*;
use crate::playback::{Recording, Synthesis};

impl Store {
    /// Exact request identity, independent of output device, level and mute.
    /// Only complete, validated 32 kHz PCM16 utterances are reusable.
    pub fn cache_speech(
        &mut self,
        key: &Synthesis,
        record: &Recording,
        budget: usize,
    ) -> Result<bool> {
        record.validate()?;
        let inputs = key.identity()?;
        let alignment =
            serde_json::to_string(&record.alignment).map_err(|_| Error::Invalid("alignment"))?;
        let size = record.pcm.len() + inputs.len() + alignment.len();
        if size > budget {
            return Ok(false);
        }
        let tx = self.0.transaction()?;
        tx.execute("DELETE FROM speech_cache WHERE inputs=?", [&inputs])?;
        tx.execute(
            "INSERT INTO speech_cache(inputs,pcm,alignment) VALUES(?,?,?)",
            params![inputs, record.pcm, alignment],
        )?;
        let limit = i64::try_from(budget).unwrap_or(i64::MAX);
        while tx.query_row("SELECT bytes FROM speech_usage", [], |r| r.get::<_, i64>(0))? > limit {
            changed(tx.execute(
                "DELETE FROM speech_cache WHERE id=(SELECT min(id) FROM speech_cache)",
                [],
            )?)?;
        }
        tx.commit()?;
        Ok(true)
    }
    pub(crate) fn has_speech(&self, key: &Synthesis) -> Result<bool> {
        Ok(self
            .0
            .prepare_cached("SELECT 1 FROM speech_cache WHERE inputs=?")?
            .exists([key.identity()?])?)
    }
    pub fn cached_speech(&self, key: &Synthesis) -> Result<Option<Recording>> {
        let row: Option<(Vec<u8>, String)> = self
            .0
            .query_row(
                "SELECT pcm,alignment FROM speech_cache WHERE inputs=?",
                [key.identity()?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((pcm, raw)) = row else {
            return Ok(None);
        };
        // A corrupt hit is distinct from a miss. Do not silently re-bill
        // an already synthesized line when local storage is damaged.
        let damaged = || Error::Invalid("Unreadable speech cache. Clear it before retrying");
        let alignment = serde_json::from_str(&raw).map_err(|_| damaged())?;
        let record = Recording { pcm, alignment };
        record.validate().map_err(|_| damaged())?;
        Ok(Some(record))
    }
    /// Number of utterances and payload bytes, excluding SQLite overhead.
    pub fn speech_usage(&self) -> Result<(u64, u64)> {
        Ok(self
            .0
            .query_row("SELECT entries,bytes FROM speech_usage", [], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
            })?)
    }
    pub fn clear_speech_cache(&mut self) -> Result<()> {
        self.0.execute("DELETE FROM speech_cache", [])?;
        Ok(())
    }
}

fn spoken_steps(db: &Connection, reply: Id) -> Result<Vec<String>> {
    let mut stmt = db.prepare_cached(
        "SELECT json_extract(e.arguments,'$.text') FROM turn t
        JOIN request q ON q.turn=t.id JOIN effect e ON e.request=q.id
        WHERE t.reply=? AND e.name='speak' AND e.state='presented' ORDER BY q.id,e.id",
    )?;
    let mut result = vec![];
    for raw in stmt.query_map([reply], |row| row.get::<_, String>(0))? {
        result.push(crate::speech::sanitize(&raw?));
    }
    Ok(result)
}

impl Store {
    pub(crate) fn spoken_steps(&self, reply: Id) -> Result<Vec<String>> {
        spoken_steps(&self.0, reply)
    }
}
impl Reader {
    /// Existence only, against one read transaction. A hit still requires
    /// validation during playback. No recording or credential leaves storage.
    pub fn replay_cached(
        &self,
        reply: Id,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        key: impl Fn(&str, Option<&str>) -> Synthesis,
    ) -> Result<bool> {
        self.snapshot(cancel, |db, cancelled| {
            let message = get(db, reply)?;
            let text = crate::speech::sanitize(&message.text);
            if message.role != Role::Assistant || text.is_empty() {
                return Ok(false);
            }
            let mut prior = None;
            let mut stmt = db.prepare_cached("SELECT 1 FROM speech_cache WHERE inputs=?")?;
            crate::playback::check_replay(&text, spoken_steps(db, reply)?, |spoken, continues| {
                if cancelled() {
                    return Err(Error::Cancelled);
                }
                let request = key(spoken, if continues { prior.as_deref() } else { None });
                let exists = stmt.exists([request.identity()?])?;
                prior = Some(request.transformed);
                Ok(exists)
            })
        })
    }
}
