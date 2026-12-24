//! A Character is the marked subset of a Preset. Bringing it into a
//! different stack copies no surrounding history, tool grants or variables.
//! Ordinary prompts are local snapshots. Shared prompts keep their pins.
use super::*;

/// The source preset owns the set. Members map local block IDs to IDs in
/// one immutable source revision. A prompt added in the destination stays
/// local and never silently becomes an update to the source.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CharacterSource {
    pub preset: Id,
    pub revision: Id,
    pub members: BTreeMap<u32, u32>,
}

#[derive(Clone, Copy)]
struct Position {
    id: u32,
    after: Option<u32>,
    rank: usize,
    enabled: bool,
    group: Option<u32>,
}

/// Keep target group headers, even empty ones. Only remove a copied group
/// when it has no other members. Otherwise moving a private prompt into it
/// and swapping the Character would drop the private prompt's conditions.
fn outgoing(doc: &Preset) -> HashSet<u32> {
    let mut ids = doc
        .blocks
        .iter()
        .filter(|b| b.options.character)
        .map(|b| b.id)
        .collect::<HashSet<_>>();
    if let Some(source) = &doc.character_source {
        let retained = doc
            .blocks
            .iter()
            .filter(|b| !b.options.character)
            .filter_map(|b| b.group)
            .collect::<HashSet<_>>();
        ids.extend(
            doc.blocks
                .iter()
                .filter(|b| {
                    matches!(b.kind, Kind::Group)
                        && source.members.contains_key(&b.id)
                        && !retained.contains(&b.id)
                })
                .map(|b| b.id),
        );
    }
    ids
}

fn positions(prior: &Preset, same_stack: bool) -> BTreeMap<u32, Position> {
    let mut placements = BTreeMap::new();
    let replacing = outgoing(prior);
    let mut anchor = None;
    for (rank, b) in prior.blocks.iter().enumerate() {
        if !replacing.contains(&b.id) {
            anchor = Some(b.id);
            continue;
        }
        let key = if same_stack {
            Some(b.id)
        } else {
            prior
                .character_source
                .as_ref()
                .and_then(|src| src.members.get(&b.id))
                .copied()
        };
        if let Some(key) = key {
            placements.insert(
                key,
                Position {
                    id: b.id,
                    after: anchor,
                    rank,
                    enabled: b.enabled,
                    group: b.group,
                },
            );
        }
    }
    placements
}

impl Preset {
    pub fn highest_block(&self) -> u32 {
        self.blocks
            .iter()
            .map(|b| b.id)
            .max()
            .unwrap_or_default()
            .max(self.reserved_block)
    }
    pub fn next_block_id(&self) -> Result<u32> {
        self.highest_block()
            .checked_add(1)
            .ok_or(Error::Invalid("Too many prompt blocks"))
    }
    pub fn without_character(&self) -> Self {
        let remove = outgoing(self);
        let mut draft = self.clone();
        draft.reserved_block = self.highest_block();
        draft.blocks.retain(|b| !remove.contains(&b.id));
        draft.character_source = None;
        draft
    }
    /// Reuse stable local IDs and an anchor relative to other instructions.
    /// If an anchor was deleted, fall back to the marker. A change to the
    /// surrounding order never requires renumbering all stored placements.
    pub(crate) fn with_character(
        &self,
        source: &Preset,
        owner: Id,
        revision: Id,
        prior: Option<&Preset>,
        same_stack: bool,
    ) -> Result<Self> {
        source.validate()?;
        self.validate()?;
        if !source.blocks.iter().any(|b| b.options.character) {
            return Err(Error::Invalid("No Character prompts in that revision"));
        }
        if source.local_only && !self.local_only {
            return Err(Error::Invalid(
                "Enable local inference for the destination before using these prompts",
            ));
        }
        let mut markers = self
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::CharacterMarker));
        let marker = markers
            .next()
            .ok_or(Error::Invalid(
                "Add a Character insertion point in Prompts first",
            ))?
            .id;
        if markers.next().is_some() {
            return Err(Error::Invalid("Keep one Character insertion point"));
        }
        let mut draft = self.without_character();
        let slots = prior.map_or_else(BTreeMap::new, |old| positions(old, same_stack));
        let groups = source
            .blocks
            .iter()
            .filter(|b| b.options.character)
            .filter_map(|b| b.group)
            .collect::<HashSet<_>>();
        let incoming = source
            .blocks
            .iter()
            .filter(|b| b.options.character || groups.contains(&b.id))
            .collect::<Vec<_>>();
        let existing = draft.blocks.iter().map(|b| b.id).collect::<HashSet<_>>();
        let local_groups = draft
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::Group))
            .map(|b| b.id)
            .collect::<HashSet<_>>();
        let mut used = existing.clone();
        let mut local = BTreeMap::new();
        // Resolve every ID first. Groups may appear after their members.
        for b in &incoming {
            if same_stack && groups.contains(&b.id) && local_groups.contains(&b.id) {
                local.insert(b.id, b.id);
                continue;
            }
            let id = if let Some(slot) = slots.get(&b.id)
                && used.insert(slot.id)
            {
                slot.id
            } else {
                let id = draft
                    .reserved_block
                    .checked_add(1)
                    .ok_or(Error::Invalid("Too many prompt blocks"))?;
                used.insert(id);
                id
            };
            draft.reserved_block = draft.reserved_block.max(id);
            local.insert(b.id, id);
        }
        let previous = same_stack
            .then_some(source.character_source.as_ref())
            .flatten();
        let mut members = CharacterSource {
            preset: previous.map_or(owner, |p| p.preset),
            revision: previous.map_or(revision, |p| p.revision),
            members: BTreeMap::new(),
        };
        let mut slots_by_anchor = BTreeMap::<_, Vec<(usize, Block)>>::new();
        for block in incoming {
            let slot = slots.get(&block.id);
            let mut b = block.clone();
            b.id = local[&block.id];
            if existing.contains(&b.id) {
                continue;
            }
            if let Some(source) = previous {
                if let Some(origin) = source.members.get(&block.id) {
                    members.members.insert(b.id, *origin);
                }
            } else {
                members.members.insert(b.id, block.id);
            }
            // Never lift a donor's group condition or turn on a disabled
            // prompt without a deliberate edit in the destination.
            b.enabled &= slot.is_none_or(|prior| prior.enabled);
            b.group = if let Some(group) = block.group {
                Some(
                    *local
                        .get(&group)
                        .ok_or(Error::Invalid("Missing Character prompt group"))?,
                )
            } else {
                slot.and_then(|s| s.group)
                    .filter(|g| local_groups.contains(g))
            };
            let after = match slot.map(|s| s.after) {
                Some(None) => None,
                Some(Some(id)) if existing.contains(&id) => Some(id),
                _ => Some(marker),
            };
            slots_by_anchor
                .entry(after)
                .or_default()
                .push((slot.map_or(usize::MAX, |s| s.rank), b));
        }
        let mut insert = |after: Option<u32>, out: &mut Vec<Block>| {
            if let Some(mut added) = slots_by_anchor.remove(&after) {
                added.sort_by_key(|(rank, _)| *rank);
                out.extend(added.into_iter().map(|(_, block)| block));
            }
        };
        let kept = std::mem::take(&mut draft.blocks);
        insert(None, &mut draft.blocks);
        for b in kept {
            let id = b.id;
            draft.blocks.push(b);
            insert(Some(id), &mut draft.blocks);
        }
        if !same_stack || previous.is_some() {
            draft.character_source = Some(members);
        }
        draft.validate()?;
        Ok(draft)
    }
}
