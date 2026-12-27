//! Presets stay ordered and versioned. Changing a model or browsing a
//! revision never edits a saved stack or changes an accepted turn.
use super::*;
use std::collections::BTreeMap;
mod audit;
mod view;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Model,
    Stack,
    Prompts,
    Rules,
    Variables,
    Presets,
    Tools,
    Preview,
    TextRules,
    Style,
}
#[derive(Clone, Copy, Debug)]
pub enum Field {
    Name,
    Xml,
    Require,
    Exclude,
    Keywords,
    Depth,
    Sticky,
    Cooldown,
    Recursion,
    Limit,
    Continue,
    Steering,
    Ranges,
    VariantProvider,
    VariantModel,
}
#[derive(Clone, Copy, Debug)]
pub enum Flag {
    Enabled,
    Character,
    Local,
    StackLocal,
    Conditional,
    Prevent,
    Exclude,
    VariantLocal,
}
#[derive(Clone, Debug)]
pub enum Control {
    Show(Tab),
    Filter(String),
    PageStack(usize),
    Mark(u32, bool),
    ClearMarks,
    Place(BlockPlacement),
    SearchBar(bool),
    Needle(String),
    Replacement(String),
    FindText(bool),
    ReplaceText(bool),
    Select(u32),
    OpenBlock(u32),
    Arrange(bool),
    EnableBlock(u32, bool),
    StepBlock(u32, bool),
    Add(Kind),
    Move(isize),
    Delete,
    RestoreHistory,
    Duplicate,
    Group(Option<u32>),
    Set(Field, String),
    Toggle(Flag, bool),
    Role(Role),
    Variant(Option<usize>),
    NewVariant,
    DropVariant,
    Variable(String),
    Value(String),
    FilterValues(String),
    ClearVariable,
    StoreVar(bool),
    EditVar(bool, String),
    AddChoice,
    UseChoice(String, usize),
    DropChoice(String, usize),
    ImportVars(Id),
    RemoveVar(bool, String),
    Complete(String),
    Name(String),
    Copy(bool),
    Rename,
    Switch(Id),
    FilterSaved(Catalog, String),
    PageSaved(Catalog, isize),
    CharacterRevision(String),
    ReviewEarlier,
    ReviewMarked(Option<Id>),
    ApplyMarked,
    CancelMarked,
    Retire(bool),
    Compare,
    Share,
    Link(Id),
    Detach,
    Update(Option<u32>),
    Tags(String),
    Expiry(String),
    Speaker(String),
    SaveCall,
    RetryPreview,
    CheckVariables,
    Allow(String, bool),
    Describe(String, Option<String>, String),
    ToolName(String, String),
    ResetTool(String),
    BlockTool(String, bool),
}
const PAGE: usize = 20;
#[derive(Debug, Clone, Copy)]
pub enum Catalog {
    Presets,
    Variables,
    Shared,
}

#[derive(Default)]
struct Picker {
    filter: String,
    page: usize,
    rows: Vec<usize>,
}
impl Picker {
    fn refresh<'a>(&mut self, entries: impl Iterator<Item = (usize, &'a str)>) {
        let needle = self.filter.to_lowercase();
        self.rows.clear();
        self.rows.extend(entries.filter_map(|(i, name)| {
            (needle.is_empty() || name.to_lowercase().contains(&needle)).then_some(i)
        }));
        self.page = self.page.min(self.pages() - 1);
    }
    fn pages(&self) -> usize {
        self.rows.len().div_ceil(PAGE).max(1)
    }
    fn visible<'a, T>(&'a self, items: &'a [T]) -> impl Iterator<Item = &'a T> {
        self.rows
            .iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .filter_map(|i| items.get(*i))
    }
}
struct Marked {
    revision: Option<Id>,
    description: String,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum VariableSource {
    Conversation,
    Plugin,
    App,
}
#[derive(Default)]
pub(super) struct Panel {
    pub tab: Tab,
    pub(super) applied_local: bool,
    arrange: bool,
    filter: String,
    page: usize,
    marked_blocks: std::collections::BTreeSet<u32>,
    search: bool,
    needle: String,
    replacement: String,
    pub(super) presets: Vec<(Id, String, Id)>,
    pickers: [Picker; 3],
    earlier: String,
    marked: Option<Marked>,
    pins: Vec<(Id, String)>,
    tools: Vec<crate::tools::Entry>,
    blocked: std::collections::BTreeSet<String>,
    updates: Vec<(u32, Id)>,
    values: BTreeMap<String, String>,
    intervals: Option<query::Query<[String; 2]>>,
    preset_name: String,
    name_edited: bool,
    reserved: std::collections::BTreeSet<String>,
    var: String,
    edit_var: Option<(bool, String)>,
    value: String,
    variable_filter: String,
    // The staged map can differ from the saved values used by Preview.
    // Keep the source of each value separate from its editable draft.
    sources: BTreeMap<String, VariableSource>,
    call_vars: BTreeMap<String, String>,
    context_edited: bool,
    tags: String,
    expiry: String,
    speaker: String,
    retire: bool,
    unsaved: BTreeMap<(Id, Id), (Option<Id>, Draft)>,
}

impl Panel {
    pub(super) fn resolving(&self) -> bool {
        self.intervals.is_some()
    }
    pub(super) fn cancel_context(&mut self) {
        self.intervals = None;
    }
    pub(super) fn poll_context(&mut self) -> Result<()> {
        if let Some(result) = self.intervals.as_ref().and_then(query::Query::poll) {
            self.intervals = None;
            if self.tab == Tab::Variables {
                for (name, value) in ["idle", "idle_sq"].into_iter().zip(result?) {
                    self.values.insert(name.to_owned(), value);
                }
            }
        }
        Ok(())
    }
    fn refresh_catalog(&mut self, catalog: Catalog, preset: Id) {
        let picker = &mut self.pickers[catalog as usize];
        match catalog {
            Catalog::Shared => picker.refresh(
                self.pins
                    .iter()
                    .enumerate()
                    .map(|(i, (_, name))| (i, name.as_str())),
            ),
            _ => picker.refresh(self.presets.iter().enumerate().filter_map(
                |(i, (id, name, _))| {
                    (!matches!(catalog, Catalog::Variables) || *id != preset)
                        .then_some((i, name.as_str()))
                },
            )),
        }
    }
    pub(super) fn clear_selection(&mut self) {
        self.marked_blocks.clear();
    }
    /// A catalog, resolved values and tool descriptions belong to the open
    /// call. Preserve only edits and the state needed to return to them.
    pub(super) fn park(&mut self) -> bool {
        self.retire = false;
        self.marked = None;
        self.marked_blocks.clear();
        self.pickers = Default::default();
        self.presets = vec![];
        self.tools = vec![];
        self.blocked.clear();
        self.pins = vec![];
        self.updates = vec![];
        self.values.clear();
        self.sources.clear();
        self.variable_filter.clear();
        self.cancel_context();
        self.reserved.clear();
        self.context_edited
            || !self.unsaved.is_empty()
            || !self.var.is_empty()
            || !self.value.is_empty()
            || self.name_edited
            || !self.replacement.is_empty()
    }
}
fn split(s: &str) -> Vec<String> {
    s.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
fn number(s: &str) -> Result<usize> {
    if s.is_empty() {
        return Ok(0);
    }
    s.parse()
        .map_err(|_| Error::Invalid("Use a nonnegative whole number"))
}
fn rule(block: &mut Block) -> Result<&mut Condition> {
    block
        .condition
        .as_mut()
        .ok_or(Error::Invalid("Enable the trigger first"))
}
fn model(block: &mut Block, index: Option<usize>) -> Result<&mut Variant> {
    index
        .and_then(|i| block.options.variants.get_mut(i))
        .ok_or(Error::Invalid("Choose a model variant"))
}
fn set(block: &mut Block, variant: Option<usize>, field: Field, s: String) -> Result<()> {
    use Field::*;
    match field {
        Name => block.name = s,
        Xml => block.options.xml = s,
        Require => block.require = s.split(',').map(|x| x.trim_start().into()).collect(),
        Exclude => block.exclude = s.split(',').map(|x| x.trim_start().into()).collect(),
        Continue => block.options.continue_message = s,
        Steering => block.options.steering_message = s,
        Limit => block.options.limit = number(&s)?,
        Ranges => block.options.hidden_ranges = s,
        Keywords => rule(block)?.keywords = s,
        Depth => rule(block)?.depth = number(&s)?,
        Sticky => rule(block)?.sticky = number(&s)?,
        Cooldown => rule(block)?.cooldown = number(&s)?,
        Recursion => {
            rule(block)?.recursion_depth = if s.is_empty() {
                None
            } else {
                Some(number(&s)?)
            }
        }
        VariantProvider => model(block, variant)?.provider = s,
        VariantModel => model(block, variant)?.model = s,
    }
    Ok(())
}
fn toggle(block: &mut Block, variant: Option<usize>, flag: Flag, value: bool) -> Result<()> {
    use Flag::*;
    match flag {
        Enabled => block.enabled = value,
        Character => block.options.character = value,
        Local => block.options.local_only = value,
        VariantLocal => model(block, variant)?.local_only = value,
        Conditional => {
            block.condition = if value {
                Some(Condition {
                    keywords: String::new(),
                    depth: 4,
                    sticky: 0,
                    cooldown: 0,
                    prevent_recursion: false,
                    exclude_recursion: false,
                    recursion_depth: None,
                })
            } else {
                None
            }
        }
        Prevent => rule(block)?.prevent_recursion = value,
        Exclude => rule(block)?.exclude_recursion = value,
        StackLocal => return Err(Error::Invalid("Select the preset")),
    }
    Ok(())
}
fn insert(doc: &mut Preset, kind: Kind) -> Result<u32> {
    let id = doc.next_block_id()?;
    let title = match kind {
        Kind::Instruction { .. } => "New prompt",
        Kind::History { .. } => "Conversation history",
        Kind::Group => "Group",
        Kind::CharacterMarker => "Character insertion point",
    };
    if matches!(kind, Kind::History { .. } | Kind::CharacterMarker)
        && doc
            .blocks
            .iter()
            .any(|b| std::mem::discriminant(&b.kind) == std::mem::discriminant(&kind))
    {
        return Err(Error::Invalid("This marker is already in the stack"));
    }
    doc.blocks.push(Block::new(id, title, kind));
    Ok(id)
}
fn edit(draft: &mut Draft, action: Control, route: &Route) -> Result<()> {
    use Control::*;
    let mut target = draft.selected();
    let mut variant = draft.variant();
    if let Set(field, value) = action {
        return draft.setting(format!("field/{field:?}"), |doc| {
            let b = doc
                .blocks
                .iter_mut()
                .find(|b| b.id == target)
                .ok_or(Error::Invalid("Choose a block"))?;
            if matches!(b.kind, Kind::History { .. })
                && !matches!(
                    field,
                    Field::Name
                        | Field::Xml
                        | Field::Limit
                        | Field::Ranges
                        | Field::Continue
                        | Field::Steering
                )
            {
                return Err(Error::Invalid(
                    "Conversation history must always be enabled",
                ));
            }
            set(b, variant, field, value)
        });
    }
    let mut doc = draft.document();
    let existing = doc.blocks.iter().position(|b| b.id == target);
    match action {
        EnableBlock(id, enabled) => {
            let block = doc
                .blocks
                .iter_mut()
                .find(|b| b.id == id)
                .ok_or(Error::Invalid("Choose a prompt"))?;
            if matches!(block.kind, Kind::History { .. }) {
                return Err(Error::Invalid("History must always be enabled"));
            }
            toggle(block, None, Flag::Enabled, enabled)?;
        }
        StepBlock(id, down) => doc.step_block(id, down)?,
        Select(id) => {
            target = id;
            variant = None
        }
        Add(kind) => {
            target = insert(&mut doc, kind)?;
            variant = None
        }
        Toggle(Flag::StackLocal, on) => doc.local_only = on,
        other => {
            let at = existing.ok_or(Error::Invalid("Choose a block"))?;
            if matches!(doc.blocks[at].kind, Kind::History { .. }) {
                match other {
                    RestoreHistory | Move(_) => {}
                    Delete
                        if doc
                            .blocks
                            .iter()
                            .any(|b| b.id != target && matches!(b.kind, Kind::History { .. })) => {}
                    _ => {
                        return Err(Error::Invalid(
                            "Conversation history must stay in the stack and always be enabled",
                        ));
                    }
                }
            }
            let b = &mut doc.blocks[at];
            match other {
                RestoreHistory if matches!(b.kind, Kind::History { .. }) => {
                    b.enabled = true;
                    b.group = None;
                    b.condition = None;
                    b.require.clear();
                    b.exclude.clear();
                }
                Move(delta) => doc.step_block(target, delta > 0)?,
                Group(Some(g)) => doc.arrange(&[target].into(), g, BlockPlacement::InGroup)?,
                Group(None) => b.group = None,
                Toggle(flag, value) => toggle(b, variant, flag, value)?,
                Role(role) => {
                    if let Kind::Instruction { role: r, .. } = &mut b.kind {
                        *r = role
                    }
                }
                Variant(i) => variant = i,
                NewVariant => {
                    let Kind::Instruction { text, .. } = &b.kind else {
                        return Err(Error::Invalid("Choose an instruction"));
                    };
                    variant = Some(b.options.variants.len());
                    b.options.variants.push(h_call::prompt::Variant {
                        provider: route.provider.clone(),
                        model: route.model.clone(),
                        text: text.clone(),
                        local_only: b.options.local_only,
                    });
                }
                DropVariant => {
                    if let Some(i) = variant.take() {
                        b.options.variants.remove(i);
                    }
                }
                Duplicate => {
                    if !matches!(b.kind, Kind::Instruction { .. }) {
                        return Err(Error::Invalid("Choose an instruction"));
                    }
                    let mut copy = b.clone();
                    target = doc.next_block_id()?;
                    copy.id = target;
                    copy.name.push_str(" copy");
                    copy.options.pin = None;
                    doc.blocks.insert(at + 1, copy);
                }
                Delete => {
                    doc.reserved_block = doc.reserved_block.max(target);
                    if let Some(src) = &mut doc.character_source {
                        src.members.remove(&target);
                    }
                    doc.blocks.remove(at);
                    for item in &mut doc.blocks {
                        if item.group == Some(target) {
                            item.group = None
                        }
                    }
                    target = doc
                        .blocks
                        .get(at)
                        .or_else(|| doc.blocks.last())
                        .map_or(0, |b| b.id);
                    variant = None;
                }
                Detach => b.options.pin = None,
                _ => return Err(Error::Invalid("Unknown prompt operation")),
            }
        }
    }
    draft.open(doc, Some(target), variant);
    Ok(())
}
fn variable(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        Err(Error::Invalid(
            "Use letters, digits, dots, hyphens and underscores for variable names",
        ))
    } else {
        Ok(name.into())
    }
}
impl CallView {
    pub(super) fn doc(&self) -> Preset {
        let mut doc = self.draft.document();
        for b in &mut doc.blocks {
            b.require = split(&b.require.join(","));
            b.exclude = split(&b.exclude.join(","));
        }
        doc
    }
}
impl Scratch {
    pub(super) fn refresh_fallback(&mut self) -> Result<()> {
        let id = self.active.plan.revision;
        let route = self.active.plan.route.clone();
        self.active.fallback = self.db.run(move |h| {
            let doc = h.db.inspect(id)?;
            let (_, ids) = doc.for_route(&route)?;
            let names = doc
                .blocks
                .iter()
                .filter(|b| b.enabled && ids.contains(&b.id))
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>();
            if names.is_empty() {
                return Ok(String::new());
            }
            Ok(format!(
                "Using default prompt text for {}",
                names.join(", ")
            ))
        })?;
        Ok(())
    }
    pub(crate) fn find_focus(&mut self) -> Option<&'static str> {
        if self.active.setup
            && self.active.prompts.tab == Tab::Prompts
            && !self.sound.open
            && self.active.review.is_none()
            && !self.files.open
            && !self.plugins.open
        {
            self.update(Input::Prompt(Control::SearchBar(true)));
            Some("prompt-find")
        } else if self.show_search() {
            Some("call-search")
        } else {
            None
        }
    }
    pub(super) fn refresh_prompts(&mut self, reset: bool) -> Result<()> {
        let mut doc = self.active.doc();
        // Keep only resolved base values here. Overlay the live draft's
        // choices in the view, including during undo and redo.
        doc.variables.clear();
        let call = self.active.call;
        self.active.prompts.cancel_context();
        let need_time = self.active.setup && self.active.prompts.tab == Tab::Variables;
        let applied = self.active.plan.revision;
        let (local_only, list, pins, updates, vars, state, tools, blocked, reserved, history) =
            self.db.run(move |h| {
                let live = h.observations();
                let mut values = h.db.call_values(call, &live)?;
                // Completion and static checks need only the keys.
                for name in ["idle", "idle_sq"] {
                    values.values.entry(name.into()).or_default();
                }
                Ok((
                    h.db.inspect(applied)?.local_only,
                    h.db.presets()?,
                    h.db.shared_prompts()?,
                    h.db.available_updates(&doc)?,
                    values,
                    h.db.call_state(call)?,
                    h.inventory(call)?,
                    h.blocked.clone(),
                    live.sampled
                        .into_keys()
                        .chain(
                            [
                                "idle",
                                "idle_sq",
                                "sq.name",
                                "sq.phases",
                                "sq.totalMsgs",
                                "window.maximized",
                                "window.dimensions",
                            ]
                            .map(str::to_owned),
                        )
                        .collect(),
                    if need_time {
                        Some((h.db.reader()?, h.db.selected(call)?, doc))
                    } else {
                        None
                    },
                ))
            })?;
        let current = &mut self.active.prompts;
        current.applied_local = local_only;
        if let Some((reader, tip, doc)) = history {
            current.intervals = Some(query::Query::start("branch-time", move |cancel| {
                reader.branch_intervals(call, tip, &doc, cancel)
            })?);
        }
        if reset || (!current.name_edited && current.preset_name.is_empty()) {
            current.name_edited = false;
            current.preset_name = list
                .iter()
                .find(|(id, _, _)| *id == self.active.preset)
                .map(|(_, name, _)| name.clone())
                .unwrap_or_default();
        }
        current.sources = vars
            .values
            .keys()
            .map(|name| {
                let source = if vars.sampled.get(name).is_some_and(|&owner| owner != 0) {
                    VariableSource::Plugin
                } else if state.variables.contains_key(name) {
                    VariableSource::Conversation
                } else {
                    VariableSource::App
                };
                (name.clone(), source)
            })
            .collect();
        if !current.context_edited && (reset || current.speaker.is_empty()) {
            current.speaker = self.active.plan.display.clone();
            current.call_vars = state.variables;
            current.tags = state.tags.into_iter().collect::<Vec<_>>().join(", ");
            current.expiry = state.expiry.to_string();
        }
        current.reserved = reserved;
        current.presets = list;
        current.marked = None;
        if reset {
            current.filter.clear();
            current.page = 0;
            current.arrange = false;
            current.pickers = Default::default();
            current.earlier.clear();
        }
        current.tools = tools;
        current.blocked = blocked;
        current.pins = pins;
        for catalog in [Catalog::Presets, Catalog::Shared, Catalog::Variables] {
            current.refresh_catalog(catalog, self.active.preset);
        }
        current.updates = updates;
        current.values = vars.values;
        Ok(())
    }
    fn use_preset(&mut self, revision: Id) -> Result<()> {
        let mut plan = self.active.plan.clone();
        let call = self.active.call;
        plan.revision = revision;
        let (setup, doc) = self.db.run(move |h| {
            let doc = h.db.inspect(revision)?;
            h.db.bind(call, &plan)?;
            Ok((
                h.db.setup(call)?.ok_or(Error::Invalid("Missing setup"))?,
                doc,
            ))
        })?;
        let panel = &mut self.active.prompts;
        if self.active.plan.revision != revision {
            panel.var.clear();
            panel.value.clear();
            panel.edit_var = None;
            // A newer revision can arrive from another conversation while
            // this editor is away. Preserve each draft against its own base.
            let (browsing, draft) = panel
                .unsaved
                .remove(&(setup.preset, revision))
                .unwrap_or_else(|| (None, Draft::preset(doc)));
            let old = std::mem::replace(&mut self.active.draft, draft);
            let prior = std::mem::replace(&mut self.active.browsing, browsing);
            if old.has_work() || prior.is_some() {
                panel.unsaved.insert(
                    (self.active.preset, self.active.plan.revision),
                    (prior, old),
                );
            }
        }
        self.active.preset = setup.preset;
        self.active.plan = setup.plan;
        self.refresh_fallback()?;
        self.active.status = format!("Revision {revision} applied for next turn");
        self.refresh_prompts(true)
    }
    pub(super) fn save_preset(&mut self) -> Result<()> {
        let doc = self.active.doc();
        let call = self.active.call;
        let preset = self.active.preset;
        let plan = self.active.plan.clone();
        self.active.plan = self.db.run(move |h| {
            let tools = h.inventory(call)?;
            doc.check_tool_names(tools.iter().map(|t| t.spec.name.as_str()))?;
            h.db.revise_and_bind(call, preset, &doc, &plan)
        })?;
        self.active.browsing = None;
        self.refresh_fallback()?;
        self.active.status = format!("Saved revision {}", self.active.plan.revision);
        self.schedule_backup();
        self.refresh_prompts(false)
    }
    pub(super) fn prompt(&mut self, action: Control) -> Result<()> {
        use Control::*;
        let call = self.active.call;
        let preset = self.active.preset;
        let panel = &mut self.active.prompts;
        if !matches!(action, Show(Tab::Preview)) {
            self.active.preview = Default::default()
        }
        if !matches!(
            action,
            Select(_) | Filter(_) | PageStack(_) | Mark(..) | Place(_)
        ) {
            panel.marked_blocks.clear();
        }
        if !matches!(action, ApplyMarked) {
            panel.marked = None;
        }
        if !matches!(action, Retire(true)) {
            panel.retire = false
        }
        if matches!(action, Speaker(_) | Expiry(_) | Tags(_)) {
            panel.context_edited = true;
        }
        match action {
            Arrange(value) => {
                panel.tab = Tab::Stack;
                panel.arrange = value;
            }
            OpenBlock(id) => {
                if !self.active.draft.base().blocks.iter().any(|b| b.id == id) {
                    return Err(Error::Invalid("Choose a prompt"));
                }
                if self.active.draft.selected() != id {
                    edit(&mut self.active.draft, Select(id), &self.active.plan.route)?;
                }
                panel.tab = Tab::Prompts;
            }
            add @ Add(_) if panel.tab == Tab::Stack => {
                panel.arrange = false;
                edit(&mut self.active.draft, add, &self.active.plan.route)?;
                panel.filter.clear();
                panel.page = self.active.draft.base().blocks.len().saturating_sub(1) / PAGE;
                panel.tab = Tab::Prompts;
            }
            Show(tab) => {
                panel.tab = tab;
                self.refresh_prompts(false)?;
            }
            Filter(s) => {
                panel.filter = s;
                panel.page = 0;
            }
            PageStack(page) => panel.page = page,
            Mark(id, true) => {
                panel.marked_blocks.insert(id);
            }
            Mark(id, false) => {
                panel.marked_blocks.remove(&id);
            }
            ClearMarks => panel.marked_blocks.clear(),
            Place(where_to) => {
                let d = &mut self.active.draft;
                let mut doc = d.document();
                doc.arrange(&panel.marked_blocks, d.selected(), where_to)?;
                self.active.status = format!("Moved {} selected blocks", panel.marked_blocks.len());
                panel.marked_blocks.clear();
                d.open(doc, Some(d.selected()), d.variant());
            }
            SearchBar(show) => {
                if show
                    && let Some(selected) = self
                        .active
                        .draft
                        .content
                        .selection()
                        .filter(|s| !s.contains(['\n', '\r']))
                {
                    panel.needle = selected;
                }
                panel.search = show;
            }
            Needle(s) => panel.needle = s,
            Replacement(s) => panel.replacement = s,
            FindText(back) => {
                self.active.status = if self.active.draft.find(&panel.needle, back) {
                    String::new()
                } else {
                    "No match in this prompt".into()
                }
            }
            ReplaceText(all) => {
                let n = self
                    .active
                    .draft
                    .replace(&panel.needle, &panel.replacement, all);
                self.active.status = format!("{n} replacements in this prompt")
            }
            Name(s) => {
                panel.preset_name = s;
                panel.name_edited = true;
            }
            Tags(s) => panel.tags = s,
            Expiry(s) => panel.expiry = s,
            Speaker(s) => panel.speaker = s,
            Variable(s) => panel.var = s,
            Value(s) => panel.value = s,
            FilterValues(s) => panel.variable_filter = s,
            ClearVariable => {
                panel.edit_var = None;
                panel.var.clear();
                panel.value.clear();
            }
            SaveCall => {
                if split(&panel.tags).iter().any(|name| observed_tag(name)) {
                    return Err(Error::Invalid(
                        "Playback and sidequest tags are set automatically. Enter only custom tags here.",
                    ));
                }
                let mut plan = self.active.plan.clone();
                plan.display = panel.speaker.trim().into();
                if plan.display.is_empty() {
                    return Err(Error::Invalid("Enter a speaker name"));
                }
                let state =
                    CallState {
                        draft: self.active.composer.text(),
                        variables: panel.call_vars.clone(),
                        tags: split(&panel.tags).into_iter().collect(),
                        expiry: panel.expiry.trim().parse().map_err(|_| {
                            Error::Invalid("Use a whole number for attachment expiry")
                        })?,
                    };
                let next = plan.clone();
                self.db.run(move |h| {
                    h.db.bind(call, &plan)?;
                    h.db.save_call_state(call, &state)
                })?;
                self.active.plan = next;
                panel.context_edited = false;
                self.active.status = "Saved conversation context".into();
                self.refresh_prompts(true)?;
            }
            EditVar(local, key) => {
                let value = if local {
                    panel.call_vars.get(&key)
                } else {
                    self.active
                        .draft
                        .base()
                        .variables
                        .get(&key)
                        .and_then(|v| v.values().get(v.selected()))
                }
                .ok_or(Error::Invalid("Variable no longer exists"))?;
                panel.var.clone_from(&key);
                panel.value.clone_from(value);
                panel.edit_var = Some((local, key));
            }
            StoreVar(local) | RemoveVar(local, _) => {
                let mut doc = self.active.draft.document();
                if let RemoveVar(_, key) = action {
                    if local {
                        panel.call_vars.remove(&key);
                    } else {
                        doc.variables.remove(&key);
                    }
                } else {
                    let name = variable(&panel.var)?;
                    if panel.reserved.contains(&name) {
                        return Err(Error::Invalid("That name belongs to live context"));
                    }
                    let old = panel
                        .edit_var
                        .as_ref()
                        .filter(|(scope, key)| *scope == local && *key != name);
                    if local {
                        if let Some((_, key)) = old {
                            if panel.call_vars.contains_key(&name) {
                                return Err(Error::Invalid(
                                    "That conversation variable already exists",
                                ));
                            }
                            panel.call_vars.remove(key);
                        }
                        panel.call_vars.insert(name, panel.value.clone());
                    } else {
                        if let Some((_, key)) = old {
                            if doc.variables.contains_key(&name) {
                                return Err(Error::Invalid("That preset variable already exists"));
                            }
                            if let Some(previous) = doc.variables.remove(key) {
                                doc.variables.insert(name.clone(), previous);
                            }
                        }
                        if let Some(v) = doc.variables.get_mut(&name) {
                            v.replace(v.selected(), panel.value.clone())?;
                        } else {
                            doc.variables
                                .insert(name, VariableValue::Text(panel.value.clone()));
                        }
                    }
                }
                if local {
                    // Rejected edits must leave the conversation save action
                    // in the same state as before validation.
                    panel.context_edited = true;
                } else {
                    self.active.draft.open(
                        doc,
                        Some(self.active.draft.selected()),
                        self.active.draft.variant(),
                    );
                }
                panel.edit_var = None;
                panel.var.clear();
                panel.value.clear();
            }
            AddChoice | UseChoice(..) | DropChoice(..) | ImportVars(_) => {
                let mut doc = self.active.draft.document();
                let missing = Error::Invalid("Choose a preset variable first");
                let remove_choice = matches!(action, DropChoice(..));
                match action {
                    AddChoice => {
                        let name = variable(&panel.var)?;
                        doc.variables
                            .get_mut(&name)
                            .ok_or(missing)?
                            .add(panel.value.clone());
                        panel.value.clear();
                        panel.edit_var = None;
                    }
                    UseChoice(name, i) | DropChoice(name, i) => {
                        let v = doc.variables.get_mut(&name).ok_or(missing)?;
                        if remove_choice {
                            v.remove(i)?
                        } else {
                            v.select(i)?
                        }
                        panel.edit_var = None;
                        panel.var.clear();
                        panel.value.clear();
                    }
                    ImportVars(rev) => {
                        if !panel
                            .presets
                            .iter()
                            .any(|(p, _, r)| *p != preset && *r == rev)
                        {
                            return Err(Error::Invalid("Choose another preset"));
                        }
                        let source = self.db.run(move |h| h.db.inspect(rev))?;
                        let added = doc.copy_variables(&source)?;
                        if added.iter().any(|name| panel.reserved.contains(name)) {
                            return Err(Error::Invalid(
                                "A copied variable conflicts with live context",
                            ));
                        }
                        self.active.status =
                            format!("{} preset variables copied into draft", added.len());
                        if added.is_empty() {
                            return Ok(());
                        }
                    }
                    _ => unreachable!(),
                }
                self.active.draft.open(
                    doc,
                    Some(self.active.draft.selected()),
                    self.active.draft.variant(),
                );
            }
            Complete(key) => self.active.draft.complete(&key),
            Switch(revision) => self.use_preset(revision)?,
            FilterSaved(catalog, q) => {
                let picker = &mut panel.pickers[catalog as usize];
                picker.filter = q;
                picker.page = 0;
                panel.refresh_catalog(catalog, preset);
            }
            PageSaved(catalog, delta) => {
                let picker = &mut panel.pickers[catalog as usize];
                picker.page = picker
                    .page
                    .saturating_add_signed(delta)
                    .min(picker.pages() - 1);
            }
            CharacterRevision(s) => panel.earlier = s,
            ReviewEarlier => {
                let rev: Id = panel
                    .earlier
                    .trim()
                    .trim_start_matches('r')
                    .parse()
                    .map_err(|_| Error::Invalid("Enter a saved revision number"))?;
                if !self.db.run(move |h| h.db.owns_revision(preset, rev))? {
                    return Err(Error::Invalid("Enter a revision of this preset"));
                }
                return self.prompt(ReviewMarked(Some(rev)));
            }
            ReviewMarked(revision) => {
                let doc = self.active.doc();
                let count = doc.blocks.iter().filter(|b| b.options.character).count();
                let description = if let Some(revision) = revision {
                    let incoming = self
                        .db
                        .run(move |h| h.db.character_draft(preset, &doc, revision))?;
                    let mut names = incoming.blocks.iter().filter(|b| b.options.character);
                    let n = names.clone().count();
                    let labels = names
                        .by_ref()
                        .take(12)
                        .map(|b| b.name.chars().take(64).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let more = if n > 12 { "…" } else { "" };
                    format!(
                        "Replace {count} marked prompts with {n} from r{revision}   ·   {labels}{more}"
                    )
                } else {
                    format!("Remove {count} marked prompts from this draft")
                };
                self.active.prompts.marked = Some(Marked {
                    revision,
                    description,
                });
            }
            ApplyMarked => {
                let Some(change) = panel.marked.take() else {
                    return Ok(());
                };
                // Re-check source retirement and the current stack before
                // applying. Never replace unrelated edits from a preview.
                let doc = self.active.doc();
                let next = if let Some(revision) = change.revision {
                    self.db
                        .run(move |h| h.db.character_draft(preset, &doc, revision))?
                } else {
                    doc.without_character()
                };
                let selected = next
                    .blocks
                    .iter()
                    .find(|b| b.options.character)
                    .or_else(|| {
                        next.blocks
                            .iter()
                            .find(|b| matches!(b.kind, Kind::CharacterMarker))
                    })
                    .map(|b| b.id);
                self.active.draft.open(next, selected, None);
                self.active.prompts.tab = Tab::Prompts;
                self.active.prompts.filter.clear();
                self.refresh_prompts(false)?;
                self.active.status =
                    "Character changed in draft. Save the preset to apply, or undo.".into();
            }
            CancelMarked => {}

            Copy(blank) => {
                let name = panel.preset_name.trim().to_string();
                if name.is_empty() {
                    return Err(Error::Invalid("Enter a preset name"));
                }
                let mut doc = if blank {
                    document("", false)
                } else {
                    self.active.doc()
                };
                if blank {
                    doc.local_only = self.active.draft.base().local_only
                }
                doc.check_history()?;
                doc.for_route(&self.active.plan.route)?;
                let rev = self.db.run(move |h| {
                    let id = h.db.new_preset(&name)?;
                    h.db.revise(id, &doc)
                })?;
                self.use_preset(rev)?;
            }
            Rename => {
                let name = panel.preset_name.clone();
                self.db.run(move |h| h.db.rename_preset(preset, &name))?;
                self.refresh_prompts(true)?;
            }
            Retire(false) => panel.retire = true,
            Retire(true) if panel.retire => {
                self.db.run(move |h| h.db.retire(preset))?;
                panel.retire = false;
                self.active.status = "Preset retired. Select a replacement to send.".into();
                self.refresh_prompts(true)?;
            }
            Compare => {
                let current = self.active.plan.revision;
                let prior = self.db.run(move |h| h.db.inspect(current))?;
                self.active.preview = compare(&prior, &self.active.doc()).into();
                self.active.prompts.tab = Tab::Preview;
            }
            Share => {
                let mut doc = self.active.doc();
                let selected = self.active.draft.selected();
                let doc = self.db.run(move |h| {
                    h.db.publish_prompt(&mut doc, selected)?;
                    Ok(doc)
                })?;
                self.active.status = if doc.local_only {
                    "Published for local inference only, including all variants. Save this preset to pin it."
                } else {
                    "Published shared prompt. Save this preset to pin it."
                }.into();
                self.active
                    .draft
                    .open(doc, Some(selected), self.active.draft.variant());
                self.refresh_prompts(false)?;
            }
            Link(pin) => {
                let mut doc = self.active.doc();
                let mut b = self.db.run(move |h| h.db.pinned(pin))?;
                b.id = doc.next_block_id()?;
                let target = b.id;
                doc.blocks.push(b);
                self.active.draft.open(doc, Some(target), None);
            }
            Update(only) => {
                let doc = self.active.doc();
                let doc = self.db.run(move |h| h.db.adopt_updates(&doc, only))?;
                self.active.draft.open(
                    doc,
                    Some(self.active.draft.selected()),
                    self.active.draft.variant(),
                );
                self.save_preset()?;
            }
            RetryPreview => self.preview(true)?,
            CheckVariables => {
                self.refresh_prompts(false)?;
                self.active.preview = audit::check(&self.active.doc(), &self.active.prompts).into();
                self.active.prompts.tab = Tab::Preview;
            }
            BlockTool(key, blocked) => {
                panel.blocked = self.db.run(move |h| {
                    h.block_action(key, blocked)?;
                    Ok(h.blocked.clone())
                })?;
                self.active.status = if blocked {
                    "Blocked across all presets. Previous effects stay in place."
                } else {
                    "Unblocked for the next turn where enabled."
                }
                .into();
                self.schedule_backup();
            }
            ToolName(key, value) => {
                self.active
                    .draft
                    .setting(format!("tool-name/{key}"), |doc| {
                        doc.tools.entry(key).or_default().model_name = value;
                        Ok::<(), Error>(())
                    })?;
            }
            ResetTool(key) => {
                let mut doc = self.active.draft.document();
                let enabled = doc.tools.remove(&key).is_some_and(|v| v.enabled);
                if enabled {
                    doc.tools.entry(key).or_default().enabled = true;
                }
                self.active.draft.open(
                    doc,
                    Some(self.active.draft.selected()),
                    self.active.draft.variant(),
                );
            }
            Describe(key, field, value) => {
                self.active
                    .draft
                    .setting(format!("tool/{key}/{field:?}"), |doc| {
                        let entry = doc.tools.entry(key).or_default();
                        if let Some(name) = field {
                            entry.fields.insert(name, value);
                        } else {
                            entry.description = value;
                        }
                        Ok::<(), Error>(())
                    })?;
            }
            Allow(key, on) => {
                let mut doc = self.active.draft.document();
                doc.tools.entry(key).or_default().enabled = on;
                self.active.draft.open(
                    doc,
                    Some(self.active.draft.selected()),
                    self.active.draft.variant(),
                );
            }
            other => edit(&mut self.active.draft, other, &self.active.plan.route)?,
        }
        Ok(())
    }
    pub(super) fn preview(&mut self, retry: bool) -> Result<()> {
        let call = self.active.call;
        let route = self.active.plan.route.clone();
        let (doc, fallback) = self.active.doc().for_route(&route)?;
        let reply = if retry {
            Some(
                self.active
                    .deck
                    .get(self.active.index)
                    .ok_or(Error::Invalid("Choose a reply"))?
                    .assistant,
            )
        } else {
            None
        };
        let composer = self.active.composer.text();
        let count = self.staged_count();
        let (db, tip, live) = self.db.run(move |h| {
            let tip = match reply {
                Some(id) => h.db.message(id)?.parent,
                None => h.db.selected(call)?,
            };
            Ok((h.db.reader()?, tip, h.observations()))
        })?;
        let pending = (reply.is_none() && (!composer.trim().is_empty() || count > 0))
            .then(|| (composer, count, stamp()));
        let text_only = self.text_only();
        let outgoing = self.prose.preview()?;
        self.prepare_report(
            "preview-prompt",
            "Preparing prompt…".into(),
            move |cancel| {
                let parts = db.preview_draft(call, tip, &doc, &live, pending, cancel.clone())?;
                let cancelled = || cancel.load(std::sync::atomic::Ordering::Acquire);
                let files = |count: usize| match count {
                    0 => String::new(),
                    1 if text_only => "  [1 attachment label only]".into(),
                    _ if text_only => format!("  [{count} attachment labels only]"),
                    _ => format!("  [{count} attached]"),
                };
                let report = parts
                    .iter()
                    .map(|p| {
                        if cancelled() {
                            return Err(Error::Cancelled);
                        }
                        let adjust = |v: &str| -> Result<String> {
                            if let Some(rule) = &outgoing
                                && !v.is_empty()
                            {
                                Ok(rule.apply(v)?.into_owned())
                            } else {
                                Ok(v.to_owned())
                            }
                        };
                        let mut row =
                            format!("{}{}   ", p.role.label(), files(p.attachments.len()));
                        if p.rounds.is_empty() {
                            row.push_str(&adjust(&p.text)?);
                        }
                        for r in &p.rounds {
                            if let Some(input) = &r.steer {
                                row.push_str(&format!(
                                    "\n  User steer{}   {}",
                                    files(r.attachments.len()),
                                    adjust(input)?
                                ));
                                if !r.text.is_empty() {
                                    row.push_str("\n  Assistant   ");
                                }
                            }
                            if !r.text.is_empty() {
                                row.push_str(&adjust(&r.text)?);
                            }
                            for c in &r.calls {
                                row.push_str(&format!(
                                    "\n  {}  {}   {}   {}",
                                    c.name,
                                    c.arguments,
                                    c.state,
                                    c.result.as_deref().unwrap_or("")
                                ));
                            }
                        }
                        Ok(row)
                    })
                    .collect::<Result<Vec<_>>>()?
                    .join("\n")
                    .into();
                let status = if fallback.is_empty() {
                    format!("Preview  ·  {} parts", parts.len())
                } else {
                    format!("Using default text for blocks {fallback:?}")
                };
                Ok((report, Some(status)))
            },
        )
    }
}

fn compare(original: &Preset, draft: &Preset) -> String {
    let mut diff = vec![];
    if original.tools != draft.tools {
        diff.push(format!(
            "Tool settings\n- {:?}\n+ {:?}",
            original.tools, draft.tools
        ))
    }
    if original.variables != draft.variables {
        diff.push(format!(
            "Variables\n- {:?}\n+ {:?}",
            original.variables, draft.variables
        ))
    }
    if original.character_source != draft.character_source {
        let origin = |p: &Preset| {
            p.character_source
                .as_ref()
                .map_or("This preset".to_owned(), |c| {
                    format!("Preset {} · r{}", c.preset, c.revision)
                })
        };
        diff.push(format!(
            "Character source   {} → {}",
            origin(original),
            origin(draft)
        ));
    }
    if original.local_only != draft.local_only {
        diff.push(format!(
            "Local only   {} → {}",
            original.local_only, draft.local_only
        ))
    }
    for (idx, b) in original.blocks.iter().enumerate() {
        match draft.blocks.iter().enumerate().find(|(_, v)| v.id == b.id) {
            None => diff.push(format!("Removed  {}", b.name)),
            Some((n, v)) => {
                if n != idx {
                    diff.push(format!("{}   {} → {}", b.name, idx + 1, n + 1))
                }
                if v != b {
                    diff.push(format!("{}\n- {b:#?}\n+ {v:#?}", b.name))
                }
            }
        }
    }
    for b in draft
        .blocks
        .iter()
        .filter(|b| !original.blocks.iter().any(|v| v.id == b.id))
    {
        diff.push(format!("Added  {b:#?}"))
    }
    if diff.is_empty() {
        "Matches the applied revision".into()
    } else {
        diff.join("\n\n")
    }
}

#[test]
fn branch_times_only_load_for_the_visible_variables_panel() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let last = app.db.run(move |h| {
        h.db.append(
            call,
            Line {
                role: Role::Assistant,
                text: "Before",
                name: "Fixture",
                speaker: None,
                stamp: 1000,
            },
        )?;
        h.db.append(
            call,
            Line {
                role: Role::User,
                text: "After",
                name: "Pat",
                speaker: None,
                stamp: 121_000,
            },
        )?;
        h.db.append(
            call,
            Line {
                role: Role::Assistant,
                text: "Welcome back",
                name: "Fixture",
                speaker: None,
                stamp: 122_000,
            },
        )
    })?;
    app.refresh(last)?;
    app.handle(Input::Setup)?;
    app.handle(Input::Prompt(Control::Show(Tab::Prompts)))?;
    assert!(!app.active.prompts.resolving());
    assert_eq!(app.active.prompts.values["idle"], "");
    app.handle(Input::Prompt(Control::Show(Tab::Variables)))?;
    assert!(app.active.prompts.resolving());
    let end = Instant::now() + std::time::Duration::from_secs(4);
    while app.active.prompts.resolving() {
        app.poll()?;
        assert!(Instant::now() < end);
        std::thread::yield_now();
    }
    assert_eq!(app.active.prompts.values["idle"], "2 minutes");
    assert_eq!(app.active.prompts.values["idle_sq"], "");
    app.handle(Input::Prompt(Control::Show(Tab::Variables)))?;
    app.handle(Input::Files(files::Action::Open))?;
    assert!(!app.active.prompts.resolving());
    Ok(())
}
