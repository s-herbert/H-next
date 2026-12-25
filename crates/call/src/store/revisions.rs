use super::*;
use crate::prompt::{Block, Kind, Preset};

/// Placement, grouping and the enabled switch belong to each preset. The
/// remaining instruction content is a snapshot of a shared revision.
fn content(block: &Block) -> Result<Block> {
    if !matches!(block.kind, Kind::Instruction { .. }) {
        return Err(Error::Invalid("only instructions can be shared"));
    }
    let mut b = block.clone();
    b.id = 0;
    b.enabled = true;
    b.group = None;
    b.options.pin = None;
    Preset {
        blocks: vec![b.clone()],
        ..Default::default()
    }
    .validate()?;
    Ok(b)
}

impl Store {
    /// An unpinned block creates a new identity. Publishing an edit must
    /// name the current revision, to avoid clobbering a newer shared edit.
    pub fn publish_prompt(&mut self, doc: &mut Preset, id: u32) -> Result<Id> {
        let block = doc
            .blocks
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(Error::Invalid("Select a prompt"))?;
        let mut shared = content(block)?;
        // An exact variant replaces the default's route rule. Carry the
        // donor's stronger rule on every selectable text in this revision.
        if doc.local_only {
            shared.options.local_only = true;
            for variant in &mut shared.options.variants {
                variant.local_only = true;
            }
        }
        let data = serde_json::to_string(&shared)
            .map_err(|_| Error::Invalid("prompt serialization failed"))?;
        let tx = self.0.transaction()?;
        let prompt = if let Some(pin) = block.options.pin {
            tx.query_row("SELECT prompt FROM prompt_revision r WHERE id=? AND id=(SELECT max(id) FROM prompt_revision WHERE prompt=r.prompt)",
                [pin],|r|r.get::<_,Id>(0)).optional()?.ok_or(Error::Invalid("adopt newer revision or detach before editing"))?
        } else {
            tx.execute("INSERT INTO shared_prompt DEFAULT VALUES", [])?;
            tx.last_insert_rowid()
        };
        tx.execute(
            "INSERT INTO prompt_revision(prompt,content) VALUES(?,?)",
            params![prompt, data],
        )?;
        let pin = tx.last_insert_rowid();
        tx.commit()?;
        shared.options.pin = Some(pin);
        block.options = shared.options;
        Ok(pin)
    }
    pub fn pinned(&self, pin: Id) -> Result<Block> {
        let raw: String = self.0.query_row(
            "SELECT content FROM prompt_revision WHERE id=?",
            [pin],
            |r| r.get(0),
        )?;
        let mut b: Block =
            serde_json::from_str(&raw).map_err(|_| Error::Invalid("bad prompt revision"))?;
        b.options.pin = Some(pin);
        Ok(b)
    }
    pub(super) fn check_pins(&self, doc: &Preset) -> Result<()> {
        for b in &doc.blocks {
            if let Some(id) = b.options.pin
                && content(b)? != content(&self.pinned(id)?)?
            {
                return Err(Error::Invalid(
                    "publish or detach changed instructions before saving",
                ));
            }
        }
        Ok(())
    }
    pub fn available_updates(&self, doc: &Preset) -> Result<Vec<(u32, Id)>> {
        let mut stmt=self.0.prepare_cached("SELECT max(id) FROM prompt_revision WHERE prompt=(SELECT prompt FROM prompt_revision WHERE id=?)")?;
        let mut updates = vec![];
        for block in &doc.blocks {
            if let Some(pin) = block.options.pin {
                let newest = stmt.query_row([pin], |r| r.get::<_, Id>(0))?;
                if newest != pin {
                    updates.push((block.id, newest));
                }
            }
        }
        Ok(updates)
    }
    /// Review or edit the returned draft before explicitly creating a new
    /// preset revision. No other binding is advanced by this operation.
    pub fn adopt_updates(&self, doc: &Preset, only: Option<u32>) -> Result<Preset> {
        self.check_pins(doc)?;
        let mut draft = doc.clone();
        let updates = self
            .available_updates(doc)?
            .into_iter()
            .collect::<std::collections::HashMap<_, _>>();
        for b in &mut draft.blocks {
            if only.is_none_or(|id| id == b.id)
                && let Some(&pin) = updates.get(&b.id)
            {
                let mut latest = self.pinned(pin)?;
                latest.id = b.id;
                latest.group = b.group;
                latest.enabled = b.enabled;
                *b = latest;
            }
        }
        draft.validate()?;
        Ok(draft)
    }
    pub fn revisions(&self, preset: Id) -> Result<Vec<Id>> {
        Ok(self
            .0
            .prepare("SELECT id FROM revision WHERE preset=? ORDER BY id")?
            .query_map([preset], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl Store {
    /// Activate the new immutable revision in the same transaction that
    /// publishes it. A rejected route must not leave a phantom latest version.
    pub fn revise_and_bind(
        &mut self,
        call: Id,
        preset: Id,
        doc: &Preset,
        plan: &Plan,
    ) -> Result<Plan> {
        doc.check_history()?;
        doc.for_route(&plan.route)?;
        self.check_pins(doc)?;
        if plan.speaker.trim().is_empty() || plan.display.trim().is_empty() {
            return Err(Error::Invalid("Missing speaker name"));
        }
        let tx = self.0.transaction()?;
        let mut next = plan.clone();
        next.revision=tx.query_row("INSERT INTO revision(preset,document) SELECT id,? FROM preset WHERE id=? AND NOT removed RETURNING id",
            params![serde_json::to_string(doc).map_err(|_|Error::Invalid("Invalid preset"))?,preset],|r|r.get(0)).optional()?.ok_or(Error::Invalid("Choose a different preset"))?;
        changed(tx.execute("INSERT INTO binding(conversation,revision,route,speaker,display) VALUES (?,?,?,?,?)
         ON CONFLICT(conversation) DO UPDATE SET revision=excluded.revision,route=excluded.route,speaker=excluded.speaker,display=excluded.display",
         params![call,next.revision,serde_json::to_string(&plan.route).map_err(|_|Error::Invalid("Invalid destination"))?,plan.speaker,plan.display])?)?;
        tx.commit()?;
        Ok(next)
    }
}

/// The partial index only has entries for revisions that actually imported
/// a set. One lookup finds the most recent saved use in the destination.
/// Draft changes, preview and Undo never modify another conversation.
const LAST_PLACEMENT: &str = "SELECT id FROM revision WHERE preset=?1
    AND json_extract(document,'$.character_source.preset')=?2 ORDER BY id DESC LIMIT 1";

impl Store {
    pub fn character_draft(&self, preset: Id, current: &Preset, revision: Id) -> Result<Preset> {
        let owner: Id = self
            .0
            .query_row(
                "SELECT r.preset FROM revision r JOIN preset p ON p.id=r.preset
              WHERE r.id=? AND NOT p.removed",
                [revision],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Invalid("Character source no longer available"))?;
        let source = self.inspect(revision)?;
        let previous;
        let same = owner == preset;
        let prior = if same {
            Some(&source)
        } else if current
            .character_source
            .as_ref()
            .is_some_and(|s| s.preset == owner)
        {
            Some(current)
        } else {
            previous = self
                .0
                .prepare_cached(LAST_PLACEMENT)?
                .query_row(params![preset, owner], |r| r.get(0))
                .optional()?
                .map(|id| self.inspect(id))
                .transpose()?;
            previous.as_ref()
        };
        let draft = current.with_character(&source, owner, revision, prior, same)?;
        self.check_pins(&draft)?;
        Ok(draft)
    }

    /// A manually specified revision in this stack can restore just its
    /// Character prompts without rolling back any surrounding instructions.
    pub fn owns_revision(&self, preset: Id, revision: Id) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM revision WHERE preset=? AND id=?)",
            params![preset, revision],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    #[test]
    fn thousands_of_untouched_sets_need_no_placement_rows() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::create(&root.path().join("many.sqlite"))?;
        let target = db.new_preset("destination")?;
        let mut doc = Preset {
            blocks: vec![
                Block::new(
                    1,
                    "history",
                    Kind::History {
                        welcome: String::new(),
                    },
                ),
                Block::new(2, "marker", Kind::CharacterMarker),
            ],
            ..Default::default()
        };
        db.revise(target, &doc)?;
        let mut prompt = Block::new(
            3,
            "member",
            Kind::Instruction {
                role: Role::System,
                text: "Member".into(),
            },
        );
        prompt.options.character = true;
        doc.blocks.push(prompt);
        let tx = db.0.transaction()?;
        tx.execute_batch(
            "WITH RECURSIVE sets(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM sets WHERE id<3000)
            INSERT INTO preset(name) SELECT 'Source '||id FROM sets;",
        )?;
        tx.execute(
            "INSERT INTO revision(preset,document) SELECT id,?1 FROM preset WHERE id!=?2",
            params![serde_json::to_string(&doc).unwrap(), target],
        )?;
        tx.commit()?;
        let last = db.0.last_insert_rowid();
        let count = |db: &Store| {
            db.0.query_row(
                "SELECT count(*) FROM revision INDEXED BY by_character_source
            WHERE json_extract(document,'$.character_source.preset') IS NOT NULL",
                [],
                |r| r.get::<_, Id>(0),
            )
        };
        assert_eq!(count(&db)?, 0);
        let draft = db.character_draft(target, &doc.without_character(), last)?;
        assert_eq!(count(&db)?, 0);
        let rev = db.revise(target, &draft)?;
        assert_eq!(count(&db)?, 1);
        let owner = draft.character_source.unwrap().preset;
        let plan = db.0.query_row(
            &format!("EXPLAIN QUERY PLAN {LAST_PLACEMENT}"),
            params![target, owner],
            |r| r.get::<_, String>(3),
        )?;
        assert!(
            plan.contains("SEARCH") && plan.contains("by_character_source"),
            "{plan}"
        );
        assert_eq!(
            db.0.query_row(LAST_PLACEMENT, params![target, owner], |r| r
                .get::<_, Id>(0))?,
            rev
        );
        Ok(())
    }
}
