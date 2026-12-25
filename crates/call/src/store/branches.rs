use super::*;

#[derive(Debug, PartialEq, Eq)]
pub enum ContextItem {
    Line(Message),
    Entry { child: Id, summary: String },
    Checkpoint { child: Id, summary: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestState {
    Active,
    Paused,
    Ended,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inheritance {
    #[default]
    Summary,
    Full,
}

/// A review edits a child or launches from the selected parent. IDs in
/// these cases identify different tables, so keep the targets explicit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryTarget {
    Launch { parent: Id, anchor: Id },
    Child(Id),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub mode: Inheritance,
    pub anchor: Id,
    pub summary: Option<String>,
}

impl Store {
    pub fn quest_at(&self, anchor: Id) -> Result<Option<Id>> {
        Ok(self
            .0
            .query_row(
                "SELECT child FROM sidequest WHERE anchor=?",
                [anchor],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn return_summary(&self, child: Id) -> Result<Option<String>> {
        Ok(self.0.query_row(
            "SELECT summary FROM sidequest WHERE child=?",
            [child],
            |r| r.get(0),
        )?)
    }
    pub fn return_source(&self, child: Id) -> Result<Vec<ContextItem>> {
        self.entry(child)?;
        let Some(tip) = self.selected(child)? else {
            return Ok(vec![]);
        };
        Ok(self
            .path(tip, usize::MAX)?
            .into_iter()
            .filter(|m| !m.hidden && !m.text.trim().is_empty())
            .map(ContextItem::Line)
            .collect())
    }
    pub fn entry(&self, child: Id) -> Result<Entry> {
        self.find_entry(child)?
            .ok_or(Error::Invalid("Sidequest not found"))
    }
    fn find_entry(&self, child: Id) -> Result<Option<Entry>> {
        Ok(self
            .0
            .query_row(
                "SELECT anchor,full_history,entry_summary FROM sidequest WHERE child=?",
                [child],
                |r| {
                    Ok(Entry {
                        anchor: r.get(0)?,
                        mode: if r.get::<_, bool>(1)? {
                            Inheritance::Full
                        } else {
                            Inheritance::Summary
                        },
                        summary: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }
    pub fn inherit(&mut self, child: Id, mode: Inheritance) -> Result<()> {
        changed(self.0.execute(
            "UPDATE sidequest SET full_history=? WHERE child=?",
            params![mode == Inheritance::Full, child],
        )?)
    }
    pub fn save_entry(&mut self, child: Id, summary: &str) -> Result<()> {
        if summary.trim().is_empty() {
            return Err(Error::Invalid("empty entry summary"));
        }
        changed(self.0.execute(
            "UPDATE sidequest SET entry_summary=? WHERE child=?",
            params![summary, child],
        )?)
    }
    /// Rebuild from the current parent branch, independently of the child's mode.
    pub fn entry_source(&self, child: Id) -> Result<Vec<ContextItem>> {
        let entry = self.entry(child)?;
        self.with_checkpoints(self.path(entry.anchor, usize::MAX)?, child)
    }
    pub fn regenerate_entry(
        &mut self,
        child: Id,
        summarize: impl FnOnce(&[ContextItem]) -> Result<String>,
    ) -> Result<()> {
        let summary = summarize(&self.entry_source(child)?)?;
        self.save_entry(child, &summary)
    }

    pub fn launch(&mut self, anchor: Id, title: &str) -> Result<Id> {
        self.launch_planned(anchor, title, QuestPlan::default())
    }
    pub fn launch_planned(&mut self, anchor: Id, title: &str, plan: QuestPlan) -> Result<Id> {
        let tx = self.0.unchecked_transaction()?;
        let child = self.insert_child(None, anchor, title, plan)?;
        // A model-created quest has no reviewed entry yet. It must not
        // silently enable full history in order to resolve that gap.
        tx.commit()?;
        Ok(child)
    }
    /// Either the entire reviewed entry lands, including the name and
    /// inheritance choice, or relaunch shows the previous state.
    pub fn commit_entry(
        &mut self,
        target: EntryTarget,
        title: &str,
        plan: QuestPlan,
        summary: Option<&str>,
    ) -> Result<Id> {
        if summary.is_some_and(|s| s.trim().is_empty()) {
            return Err(Error::Invalid("Enter a summary or use full history"));
        }
        let tx = self.0.unchecked_transaction()?;
        let child = match target {
            EntryTarget::Launch { parent, anchor } => {
                self.insert_child(Some(parent), anchor, title, plan)?
            }
            EntryTarget::Child(id) => {
                plan.validate(title)?;
                changed(tx.execute(
                    "UPDATE sidequest SET phases=?,total_msgs=? WHERE child=?",
                    params![plan.phases, plan.total, id],
                )?)?;
                changed(tx.execute(
                    "UPDATE conversation SET title=? WHERE id=?",
                    params![title.trim(), id],
                )?)?;
                id
            }
        };
        // Full history keeps the last reviewed summary for a later switch.
        changed(tx.execute("UPDATE sidequest SET full_history=?,entry_summary=coalesce(?,entry_summary) WHERE child=?",
            params![summary.is_none(),summary,child])?)?;
        tx.commit()?;
        Ok(child)
    }
    fn insert_child(
        &self,
        parent: Option<Id>,
        anchor: Id,
        title: &str,
        plan: QuestPlan,
    ) -> Result<Id> {
        plan.validate(title)?;
        let m = self.message(anchor)?;
        if m.role != Role::Assistant
            || parent.is_some_and(|p| p != m.conversation)
            || self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM sidequest WHERE child=?)",
                [m.conversation],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::Invalid("requires a main call reply"));
        }
        self.0
            .execute("INSERT INTO conversation(title) VALUES(?)", [title.trim()])?;
        let child = self.0.last_insert_rowid();
        self.0.execute(
            "INSERT INTO sidequest(child,main,anchor,status,phases,total_msgs) VALUES(?,?,?,'active',?,?)",
            params![child,m.conversation,anchor,plan.phases,plan.total],
        )?;
        self.0.execute("INSERT INTO binding SELECT ?,revision,route,speaker,display FROM binding WHERE conversation=?",[child,m.conversation])?;
        // Start with the same attachment lifetime. Never copy a parent
        // draft, session variables or tags into the new conversation.
        self.0.execute("INSERT INTO call_state(conversation,expiry) SELECT ?,expiry FROM call_state WHERE conversation=? AND expiry>0",[child,m.conversation])?;
        Ok(child)
    }
    pub fn enter(&self, main: Id) -> Result<Id> {
        Ok(self
            .0
            .query_row(
                "SELECT child FROM sidequest WHERE main=? AND status='active'",
                [main],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(main))
    }
    /// A reviewed return updates the same checkpoint. None leaves it untouched.
    pub fn transition(
        &mut self,
        child: Id,
        state: QuestState,
        reviewed: Option<&str>,
    ) -> Result<()> {
        let status = match state {
            QuestState::Active => "active",
            QuestState::Paused => "paused",
            QuestState::Ended => "ended",
        };
        changed(self.0.execute(
            "UPDATE sidequest SET status=?,summary=coalesce(?,summary) WHERE child=?",
            params![status, reviewed, child],
        )?)
    }
    /// Call with the resolved branch point, never the displayed deck.
    pub fn context(&self, call: Id, tip: Option<Id>, limit: usize) -> Result<Vec<ContextItem>> {
        let mut local = match tip {
            None => vec![],
            Some(id) => {
                if self.message(id)?.conversation != call {
                    return Err(Error::Invalid("foreign tip"));
                }
                self.path(id, limit)?
            }
        };
        let mut items = vec![];
        // The last local message (or a pending preview) can fill the window.
        // Entry review is still required even when no inherited text fits.
        if let Some(entry) = self.find_entry(call)? {
            match entry.mode {
                Inheritance::Full if local.len() < limit => {
                    let mut inherited = self.path(entry.anchor, limit - local.len())?;
                    inherited.append(&mut local);
                    local = inherited;
                }
                Inheritance::Full => {}
                Inheritance::Summary => {
                    let summary = entry.summary.ok_or(Error::Invalid(
                        "Set an entry summary or choose full history",
                    ))?;
                    if local.len() < limit {
                        items.push(ContextItem::Entry {
                            child: call,
                            summary,
                        });
                    }
                }
            }
        }
        items.extend(self.with_checkpoints(local, call)?);
        Ok(items)
    }
    pub(super) fn with_checkpoints(
        &self,
        mut local: Vec<Message>,
        call: Id,
    ) -> Result<Vec<ContextItem>> {
        // Only fetch summaries attached to this visible path. A child must
        // never inherit its own checkpoint or another swipe's summary.
        local.retain(|m| !m.hidden);
        let anchors = local
            .iter()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| m.id)
            .collect::<Vec<_>>();
        let mut checkpoints = std::collections::HashMap::new();
        let mut stmt = self.0.prepare_cached(
            "SELECT anchor,child,summary FROM json_each(?) j JOIN sidequest s ON s.anchor=j.value
             WHERE child<>? AND summary IS NOT NULL",
        )?;
        let mut rows = stmt.query(params![serde_json::Value::from(anchors).to_string(), call])?;
        while let Some(row) = rows.next()? {
            checkpoints.insert(
                row.get::<_, Id>(0)?,
                ContextItem::Checkpoint {
                    child: row.get(1)?,
                    summary: row.get(2)?,
                },
            );
        }
        let mut items = Vec::with_capacity(local.len() + checkpoints.len());
        for m in local {
            let id = m.id;
            items.push(ContextItem::Line(m));
            items.extend(checkpoints.remove(&id));
        }
        Ok(items)
    }

    pub fn delete(&mut self, id: Id, include_sidequest: bool) -> Result<()> {
        let m = self.message(id)?;
        let selected = self.selected(m.conversation)?;
        let siblings = self.swipes(id)?;
        let index = siblings
            .iter()
            .position(|x| *x == id)
            .ok_or(Error::Invalid("missing swipe"))?;
        let next = siblings
            .get(index + 1)
            .or_else(|| index.checked_sub(1).map(|i| &siblings[i]))
            .copied();
        let tx = self.0.transaction()?;
        if let Some(child) = tx
            .query_row("SELECT child FROM sidequest WHERE anchor=?", [id], |r| {
                r.get::<_, Id>(0)
            })
            .optional()?
        {
            if !include_sidequest {
                return Err(Error::Invalid("confirm transcript deletion"));
            }
            tx.execute("DELETE FROM conversation WHERE id=?", [child])?;
        }
        let mut parent = m.parent;
        let mut pair = None;
        if let Some(user) = m.parent
            && m.role == Role::Assistant
        {
            let p = get(&tx, user)?;
            if p.role==Role::User && !tx.query_row("SELECT EXISTS(SELECT 1 FROM message WHERE conversation=? AND parent=? AND id<>?)",
                [m.conversation,user,id],|r|r.get::<_,bool>(0))? {
                parent=p.parent;
                pair=Some(user);
            }
        }
        tx.execute(
            "UPDATE message SET parent=? WHERE conversation=? AND parent=?",
            params![parent, m.conversation, id],
        )?;
        tx.execute("DELETE FROM message WHERE id=? OR id=?", params![id, pair])?;
        if selected == Some(id) || (pair.is_some() && selected == pair) {
            let replacement = if next.is_some() {
                next
            } else {
                let root=match parent {
                    Some(p)=>Some(p),
                    None=>tx.query_row("SELECT id FROM message WHERE conversation=? AND parent IS NULL ORDER BY stamp DESC,id LIMIT 1",
                        [m.conversation],|r|r.get(0)).optional()?
                };
                root.map(|id| leaf(&tx, m.conversation, id)).transpose()?
            };
            select(&tx, m.conversation, replacement)?;
        }
        tx.commit()?;
        Ok(())
    }
}
