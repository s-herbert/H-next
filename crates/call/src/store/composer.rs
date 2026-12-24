//! The durable half of the one-slot queue is a recoverable draft. Only
//! a live in-memory ticket can authorize consumption. Never recreate it on
//! restart, including when opening a snapshot taken during generation.
use super::*;

pub(super) fn recover(db: &Connection, turn: Option<Id>) -> Result<()> {
    db.execute(
        "UPDATE call_state AS c SET draft=p.body ||
            CASE WHEN c.draft='' OR p.body='' THEN '' ELSE ' ' END || c.draft
         FROM pending_input AS p WHERE c.conversation=p.conversation
           AND (?1 IS NULL OR p.turn=?1)",
        [turn],
    )?;
    db.execute(
        "DELETE FROM pending_input WHERE ?1 IS NULL OR turn=?1",
        [turn],
    )?;
    Ok(())
}

/// The associated turn, draft and files have to change together. A failure
/// preparing the provider request rolls all of these changes back.
pub(super) fn consume(db: &Connection, call: Id, turn: Option<Id>) -> Result<()> {
    if let Some(turn) = turn {
        changed(db.execute(
            "DELETE FROM pending_input WHERE conversation=? AND turn=?",
            [call, turn],
        )?)?;
    } else {
        if db
            .prepare("SELECT 1 FROM pending_input WHERE conversation=?")?
            .exists([call])?
        {
            return Err(Error::Invalid("Recall the queued input first"));
        }
        db.execute(
            "UPDATE call_state SET draft='' WHERE conversation=?",
            [call],
        )?;
    }
    db.execute("DELETE FROM composer_file WHERE conversation=?", [call])?;
    Ok(())
}

impl Store {
    pub fn stage_queue(&mut self, call: Id, pending: &Queued) -> Result<()> {
        let input = &pending.input;
        if input.empty()
            || input.files.len() > 8
            || input.files.iter().map(|(_, v)| v.len()).sum::<usize>() > 32 * 1024 * 1024
        {
            return Err(Error::Invalid("Check text and attachments before queuing"));
        }
        let tx = self.0.transaction()?;
        changed(tx.execute(
            "INSERT INTO pending_input(conversation,turn,body)
            SELECT m.conversation,t.id,? FROM turn t JOIN message m ON m.id=t.reply
            WHERE m.conversation=? AND t.id=? AND NOT t.stopped",
            params![input.text, call, pending.turn],
        )?)?;
        tx.execute("INSERT INTO call_state(conversation,draft) VALUES(?,'') ON CONFLICT(conversation) DO UPDATE SET draft=''",[call])?;
        tx.execute("DELETE FROM composer_file WHERE conversation=?", [call])?;
        for (ordinal, (mime, data)) in input.files.iter().enumerate() {
            tx.execute(
                "INSERT INTO composer_file VALUES(?,?,?,?)",
                params![call, ordinal as i64, mime, data],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn return_queue(&mut self, turn: Id) -> Result<()> {
        let tx = self.0.transaction()?;
        recover(&tx, Some(turn))?;
        tx.commit()?;
        Ok(())
    }
    pub fn composer_file_count(&self, call: Id) -> Result<usize> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT count(*) FROM composer_file WHERE conversation=?1
            AND NOT EXISTS(SELECT 1 FROM pending_input WHERE conversation=?1)",
            )?
            .query_row([call], |r| r.get::<_, u32>(0))? as usize)
    }
    pub fn composer_files(&self, call: Id) -> Result<Vec<(String, Vec<u8>)>> {
        let mut files = self.0.prepare(
            "SELECT mime,data FROM composer_file
            WHERE conversation=?1 AND NOT EXISTS (SELECT 1 FROM pending_input WHERE conversation=?1)
            ORDER BY ordinal",
        )?;
        Ok(files
            .query_map([call], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    // Returned attachments precede any files staged later in the editor.
    // Removing an unrelated staged file must never change a live queue.
    pub fn remove_composer_file(&mut self, call: Id, at: usize) -> Result<()> {
        self.0.execute("DELETE FROM composer_file WHERE conversation=?1 AND ordinal=(
            SELECT ordinal FROM composer_file WHERE conversation=?1 ORDER BY ordinal LIMIT 1 OFFSET ?2)
            AND NOT EXISTS (SELECT 1 FROM pending_input WHERE conversation=?1)", params![call,at as i64])?;
        Ok(())
    }
}
