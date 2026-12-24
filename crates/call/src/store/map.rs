//! Structural navigation only. Keep bodies, blobs, provider details and
//! sidequest transcripts out of the map, even on very large threads.
use super::*;

#[derive(Debug)]
pub struct Node {
    pub id: Id,
    pub role: Role,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub depth: usize,
    pub active: bool,
    pub hidden: bool,
    pub quest: Option<QuestState>,
}
#[derive(Debug, Default)]
pub struct Branches {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub selected: Option<usize>,
}
impl Branches {
    pub fn index(&self, id: Id) -> Option<usize> {
        self.nodes.binary_search_by_key(&id, |n| n.id).ok()
    }
    pub fn siblings(&self, index: usize) -> &[usize] {
        self.nodes[index]
            .parent
            .map_or(self.roots.as_slice(), |p| &self.nodes[p].children)
    }
}
impl Store {
    pub fn branches(&self, call: Id) -> Result<Branches> {
        branches(&self.0, call, &|| false)
    }
}

impl Reader {
    /// Opening the branch map reads its cursor, tree and search ranking
    /// together. Only the selected inspector message needs its body.
    pub fn branch_map(
        &self,
        call: Id,
        query: &str,
        hit: Option<Id>,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(Branches, Vec<Id>, Message)> {
        self.snapshot(cancel, |db, cancelled| {
            let tree = branches(db, call, cancelled)?;
            let i = hit
                .and_then(|id| tree.index(id))
                .or(tree.selected)
                .ok_or(Error::Invalid("No messages in this call"))?;
            let message = get(db, tree.nodes[i].id)?;
            let hits = search::find_in_call(db, query, call, cancelled)?;
            Ok((tree, hits, message))
        })
    }
}

fn branches(db: &Connection, call: Id, cancelled: &dyn Fn() -> bool) -> Result<Branches> {
    let selected: Option<Id> = db.query_row(
        "SELECT selected FROM conversation WHERE id=?",
        [call],
        |r| r.get(0),
    )?;
    let mut graph = Branches::default();
    let mut stmt = db.prepare_cached(
        "SELECT m.id,m.parent,m.role,m.hidden,s.status FROM message m
            LEFT JOIN sidequest s ON s.anchor=m.id
            WHERE m.conversation=? ORDER BY m.id",
    )?;
    let mut rows = stmt.query([call])?;
    while let Some(row) = rows.next()? {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let id = row.get::<_, Id>(0)?;
        let i = graph.nodes.len();
        let parent = row
            .get::<_, Option<Id>>(1)?
            .map(|p| {
                graph
                    .index(p)
                    .ok_or(Error::Invalid("Conversation path is incomplete"))
            })
            .transpose()?;
        let depth = if let Some(p) = parent {
            let n = &mut graph.nodes[p];
            n.children.push(i);
            n.depth + 1
        } else {
            graph.roots.push(i);
            0
        };
        let role = match row.get::<_, String>(2)?.as_str() {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            "system" => Role::System,
            _ => return Err(Error::Invalid("Unsupported message role")),
        };
        let quest = match row.get::<_, Option<String>>(4)?.as_deref() {
            Some("active") => Some(QuestState::Active),
            Some("paused") => Some(QuestState::Paused),
            Some("ended") => Some(QuestState::Ended),
            _ => None,
        };
        graph.nodes.push(Node {
            id,
            role,
            parent,
            depth,
            children: vec![],
            hidden: row.get(3)?,
            active: false,
            quest,
        });
    }
    graph.selected = selected.and_then(|id| graph.index(id));
    let mut next = graph.selected;
    while let Some(i) = next {
        graph.nodes[i].active = true;
        next = graph.nodes[i].parent;
    }
    Ok(graph)
}
