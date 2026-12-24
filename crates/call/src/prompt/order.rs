//! Explicit stack edits. Grouping is a condition on ordinary blocks.
//! Merely opening a Preset must never sort it or move character prompts.
use super::*;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockPlacement {
    Before,
    After,
    InGroup,
}

impl Preset {
    /// Place selected blocks in their existing order. An explicitly selected
    /// group brings its members, including any previously placed elsewhere.
    /// An individual member keeps its conditions unless assigned to a group.
    pub fn arrange(
        &mut self,
        selected: &BTreeSet<u32>,
        anchor: u32,
        at: BlockPlacement,
    ) -> Result<()> {
        let target = self
            .blocks
            .iter()
            .find(|b| b.id == anchor)
            .ok_or(Error::Invalid("Choose a destination"))?;
        if selected.is_empty()
            || self
                .blocks
                .iter()
                .filter(|b| selected.contains(&b.id))
                .count()
                != selected.len()
        {
            return Err(Error::Invalid("Choose prompts in this stack"));
        }
        let groups = self
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::Group) && selected.contains(&b.id))
            .map(|b| b.id)
            .collect::<BTreeSet<_>>();
        let member = |b: &Block| {
            b.group
                .filter(|id| groups.contains(id) && !matches!(b.kind, Kind::Group))
        };
        let included = |b: &Block| selected.contains(&b.id) || member(b).is_some();
        if included(target) {
            return Err(Error::Invalid("Choose a destination outside the selection"));
        }
        if at == BlockPlacement::InGroup
            && (!matches!(target.kind, Kind::Group)
                || self
                    .blocks
                    .iter()
                    .any(|b| included(b) && !matches!(b.kind, Kind::Instruction { .. })))
        {
            return Err(Error::Invalid(
                "Only ordinary prompts can be placed inside a group",
            ));
        }
        let (mut moved, mut kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.blocks)
            .into_iter()
            .partition(included);
        let mut to = kept
            .iter()
            .position(|b| b.id == anchor)
            .expect("validated destination");
        if at != BlockPlacement::Before {
            to += 1;
            // Do not gather or normalize the destination's dispersed
            // members. The explicit group move below is the only gather.
            while kept.get(to).is_some_and(|b| b.group == Some(anchor)) {
                to += 1;
            }
        }
        let mut children = HashMap::<u32, Vec<Block>>::new();
        let mut roots = Vec::new();
        for mut block in moved.drain(..) {
            if at == BlockPlacement::InGroup {
                block.group = Some(anchor);
            }
            if let Some(id) = member(&block) {
                children.entry(id).or_default().push(block);
            } else {
                roots.push(block);
            }
        }
        for block in roots {
            let id = block.id;
            moved.push(block);
            if let Some(members) = children.remove(&id) {
                moved.extend(members);
            }
        }
        kept.splice(to..to, moved);
        self.blocks = kept;
        Ok(())
    }

    /// Top-level arrows skip neighbouring groups as a unit. Members can
    /// still move one row at a time, independently of the group marker.
    pub fn step_block(&mut self, id: u32, down: bool) -> Result<()> {
        let from = self
            .blocks
            .iter()
            .position(|b| b.id == id)
            .ok_or(Error::Invalid("Choose a block"))?;
        let by = if down { 1 } else { -1 };
        if self.blocks[from].group.is_some() {
            if let Some(to) = from
                .checked_add_signed(by)
                .filter(|i| *i < self.blocks.len())
            {
                self.blocks.swap(from, to);
            }
            return Ok(());
        }
        let mut cursor = from;
        while let Some(to) = cursor
            .checked_add_signed(by)
            .filter(|i| *i < self.blocks.len())
        {
            let neighbour = &self.blocks[to];
            if neighbour.group == Some(id) {
                cursor = to;
                continue;
            }
            // A previous group owns its contiguous children. Scattered
            // members retain their independent place in the flat order.
            let anchor = if let Some(group) = neighbour.group
                && !down
            {
                let mut at = to;
                while at > 0 && self.blocks[at].group == Some(group) {
                    at -= 1;
                }
                if self.blocks[at].id == group {
                    group
                } else {
                    neighbour.id
                }
            } else {
                neighbour.id
            };
            return self.arrange(
                &BTreeSet::from([id]),
                anchor,
                if down {
                    BlockPlacement::After
                } else {
                    BlockPlacement::Before
                },
            );
        }
        Ok(())
    }
}
