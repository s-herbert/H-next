//! Pure assembly from an explicit branch, immutable setup and already sampled
//! observations. No call to a provider, plugin or device during preview.
use crate::store::{ContextItem, Error, Id, Result, Role};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use url::{Host, Url};
mod character;
mod order;
pub use order::BlockPlacement;
mod triggers;
mod variables;
pub use character::CharacterSource;
use triggers::triggers;
pub use variables::VariableValue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transport {
    #[default]
    Auto,
    HttpStream,
    HttpJson,
}
impl Transport {
    pub fn websocket(self, supported: bool) -> bool {
        self == Self::Auto && supported
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    #[serde(default)]
    pub transport: Transport,
    /// Explicit capability for this endpoint, model and operation.
    #[serde(default)]
    pub websocket: bool,
    pub provider: String,
    pub protocol: String,
    pub endpoint: Url,
    pub model: String,
}
/// A loopback Ollama server can still select a cloud model. This catches
/// explicit tags. An alias or forwarding proxy still requires user trust.
pub fn cloud_tag(id: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    id.ends_with(":cloud") || id.ends_with("-cloud")
}

impl Route {
    pub fn check(&self, local_only: bool) -> Result<()> {
        if self.protocol == "openrouter"
            && (self.provider != "openrouter"
                || self.endpoint.as_str() != crate::generation::router::ENDPOINT
                || self.websocket
                || !crate::generation::router::concrete_model(&self.model))
        {
            return Err(Error::Invalid(
                "Choose one OpenRouter model in organization/model form on the official endpoint",
            ));
        }
        let local = match self.endpoint.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if local_only && local && cloud_tag(&self.model) {
            return Err(Error::Invalid(
                "A cloud-tagged model cannot use a local-only preset",
            ));
        }
        if local_only && !local {
            return Err(Error::Invalid(
                "This preset or an enabled instruction is local-only. Choose a model on a loopback address.",
            ));
        }
        if !(self.endpoint.scheme() == "https" || (local && self.endpoint.scheme() == "http"))
            || self.endpoint.host().is_none()
            || self.endpoint.password().is_some()
            || !self.endpoint.username().is_empty()
            || self.endpoint.query().is_some()
            || self.endpoint.fragment().is_some()
            || self.provider.trim().is_empty()
            || self.protocol.trim().is_empty()
            || self.model.trim().is_empty()
        {
            return Err(Error::Invalid("destination incompatible with preset"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub tools: BTreeMap<String, ToolSetting>,
    pub local_only: bool,
    pub variables: BTreeMap<String, VariableValue>,
    pub blocks: Vec<Block>,
    /// Imported placement metadata belongs to this stack, never to the
    /// shared prompt or the speaker of a conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_source: Option<CharacterSource>,
    #[serde(default)]
    pub reserved_block: u32,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSetting {
    /// Optional wire spelling. The owning package and the execution name
    /// stay in the immutable keys of the preset's tool map.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_name: String,
    pub enabled: bool,
    pub description: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Group,
    CharacterMarker,
    Instruction { role: Role, text: String },
    History { welcome: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    pub provider: String,
    pub model: String,
    pub text: String,
    pub local_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub continue_message: String,
    pub steering_message: String,
    pub hidden_ranges: String,
    /// Raw branch messages. Zero preserves an unbounded walk.
    pub limit: usize,
    pub pin: Option<Id>,
    pub character: bool,
    pub variants: Vec<Variant>,
    pub local_only: bool,
    /// Instruction wrapper, or the most recent user wrapper on History.
    pub xml: String,
}

impl Options {
    pub(crate) fn variant_for(&self, route: &Route) -> Option<usize> {
        self.variants
            .iter()
            .position(|v| v.provider == route.provider && v.model == route.model)
    }
    pub fn ranges(&self) -> Result<Vec<std::ops::RangeInclusive<usize>>> {
        self.hidden_ranges
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|item| {
                let (a, b) = item.split_once('-').unwrap_or((item, item));
                let number = |s: &str| {
                    s.trim()
                        .parse::<usize>()
                        .map_err(|_| Error::Invalid("Use zero-based history ranges like 0, 5-9"))
                };
                let (a, b) = (number(a)?, number(b)?);
                if a > b {
                    return Err(Error::Invalid("History ranges must be in ascending order"));
                }
                Ok(a..=b)
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    #[serde(default)]
    pub options: Options,
    pub id: u32,
    pub name: String,
    pub group: Option<u32>,
    pub enabled: bool,
    pub kind: Kind,
    pub require: Vec<String>,
    pub exclude: Vec<String>,
    pub condition: Option<Condition>,
}
impl Block {
    pub fn unrestricted(&self) -> bool {
        self.enabled
            && self.group.is_none()
            && self.condition.is_none()
            && self.require.is_empty()
            && self.exclude.is_empty()
    }
    pub fn new(id: u32, name: &str, kind: Kind) -> Self {
        Self {
            options: Options::default(),
            id,
            name: name.into(),
            group: None,
            enabled: true,
            kind,
            require: vec![],
            exclude: vec![],
            condition: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub keywords: String,
    pub depth: usize,
    pub sticky: usize,
    pub cooldown: usize,
    pub prevent_recursion: bool,
    pub exclude_recursion: bool,
    pub recursion_depth: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Observations {
    /// Zero keeps all eligible attachments. Only later visible user turns count.
    pub attachment_expiry: usize,
    pub tags: BTreeSet<String>,
    pub values: BTreeMap<String, String>,
    /// Only explicitly sampled, owner-matched names may change within a turn.
    /// 0 is core. Plugin activations are never reused.
    pub sampled: BTreeMap<String, u64>,
}

/// These gates describe facts about the branch and current transports.
/// A stored conversation tag cannot force them on after a switch or cut.
pub fn observed_tag(name: &str) -> bool {
    matches!(
        name,
        "in-sidequest" | "listening-playing" | "video-playing" | "audio-playing"
    )
}

#[derive(Debug, Default)]
pub(crate) struct LivePrompts {
    slots: Vec<(usize, String)>,
    fixed: BTreeMap<String, String>,
    owners: BTreeMap<String, u64>,
}

impl LivePrompts {
    pub(crate) fn values(&self, live: &Observations) -> BTreeMap<String, String> {
        let mut values = self.fixed.clone();
        for (key, owner) in &self.owners {
            if live.sampled.get(key) == Some(owner)
                && let Some(v) = live.values.get(key)
            {
                values.insert(key.clone(), v.clone());
            }
        }
        values
    }
    pub(crate) fn update(&self, parts: &mut [Part], live: &Observations) -> Result<()> {
        if self.slots.is_empty() {
            return Ok(());
        }
        let values = self.values(live);
        let mut budget = MAX_PROMPT_BYTES;
        for (i, template) in &self.slots {
            // Slots are only created for the original instruction blocks.
            // Insertions on continuation happen strictly after these blocks.
            parts[*i].text = expand(template, &values, &mut budget)?;
        }
        Ok(())
    }
}
/// Selection within a single immutable revision. None means base text
/// (or history), Some indexes the exact variant in that saved block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedPrompt {
    pub block: u32,
    pub variant: Option<usize>,
}
pub(crate) struct Assembly {
    pub selection: Vec<AppliedPrompt>,
    pub parts: Vec<Part>,
    pub prompts: LivePrompts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub steer: Option<String>,
    pub attachments: Vec<Id>,
    pub delivery: Option<crate::store::Progress>,
    pub text: String,
    pub calls: Vec<crate::store::RecordedEffect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub attachments: Vec<Id>,
    pub rounds: Vec<Exchange>,
    pub original: Option<Id>,
    pub role: Role,
    pub speaker: Option<String>,
    pub name: Option<String>,
    pub text: String,
}
impl Part {
    pub fn plain(role: Role, text: String) -> Self {
        Self {
            attachments: vec![],
            rounds: vec![],
            original: None,
            role,
            speaker: None,
            name: None,
            text,
        }
    }
}

pub fn portable(input: Vec<ContextItem>) -> Vec<Part> {
    input
        .into_iter()
        .map(|item| match item {
            ContextItem::Line(m) => Part {
                attachments: vec![],
                rounds: vec![],
                role: m.role,
                text: m.text,
                speaker: m.speaker,
                name: Some(m.name),
                original: Some(m.id),
            },
            ContextItem::Entry { summary, .. } | ContextItem::Checkpoint { summary, .. } => {
                Part::plain(Role::System, summary)
            }
        })
        .collect()
}

fn valid(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-".contains(c)
}
// The same single pass feeds editor hints, send, preview and continuation.
// A malformed opening cannot repeatedly scan to the end of a large prompt.
fn references(s: &str) -> impl Iterator<Item = (std::ops::Range<usize>, &str)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        loop {
            let start = pos + s[pos..].find("{{")?;
            pos = start + 2;
            let end = pos + s[pos..].find(['{', '}'])?;
            if s[end..].starts_with("}}") {
                let key = s[pos..end].trim();
                pos = end + 2;
                if !key.contains('\n') {
                    return Some((start..pos, key));
                }
                continue;
            }
            // A literal opening brace before a reference belongs outside
            // the reference. Advance at least one byte on malformed input.
            pos = if end == pos && s[end..].starts_with('{') {
                end - 1
            } else {
                end
            };
        }
    })
}

/// Syntax only. The editor never has to expand the user's actual values.
pub fn variable_names(s: &str) -> impl Iterator<Item = &str> {
    references(s).map(|(_, key)| key)
}

// This bounds repeated substitutions across the stack. No history is
// truncated and the caller can repair the template before paying for a turn.
const MAX_PROMPT_BYTES: usize = 16 * 1024 * 1024;
fn expand(s: &str, values: &BTreeMap<String, String>, budget: &mut usize) -> Result<String> {
    let mut out = String::new();
    let mut push = |piece: &str| -> Result<()> {
        *budget = budget.checked_sub(piece.len()).ok_or(Error::Invalid(
            "Expanded prompts exceed 16 MiB. Check repeated variables.",
        ))?;
        out.push_str(piece);
        Ok(())
    };
    let mut pos = 0;
    for (range, key) in references(s) {
        push(&s[pos..range.start])?;
        if !key.is_empty()
            && key.chars().all(valid)
            && let Some(v) = values.get(key)
        {
            push(v)?;
        } else {
            push(&s[range.clone()])?;
        }
        pos = range.end;
    }
    push(&s[pos..])?;
    Ok(out)
}

pub fn interpolate(s: &str, values: &BTreeMap<String, String>) -> Result<String> {
    let mut budget = MAX_PROMPT_BYTES;
    expand(s, values, &mut budget)
}

/// Caret offsets are UTF-8 byte boundaries. Replace a partially entered name
/// including its closing braces without discarding surrounding text.
pub fn complete(text: &str, caret: usize, key: &str) -> Option<(String, usize)> {
    let before = text.get(..caret)?;
    let start = before.rfind("{{")?;
    if !before[start + 2..].chars().all(valid) || key.is_empty() || !key.chars().all(valid) {
        return None;
    }
    let mut output = format!("{}{{{{{key}}}}}", &before[..start]);
    let next = output.len();
    let suffix = &text[caret..];
    let tail = suffix.trim_start_matches(valid).trim_start();
    output.push_str(
        tail.strip_prefix("}}")
            .or_else(|| tail.strip_prefix('}'))
            .unwrap_or(suffix),
    );
    Some((output, next))
}

impl Preset {
    /// Only whole stacks need history. Individual shared revisions and
    /// recoverable drafts can still be inspected and repaired without it.
    pub fn check_history(&self) -> Result<()> {
        let mut markers = self
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::History { .. }));
        let Some(history) = markers.next() else {
            return Err(Error::Invalid("Add a chat history marker"));
        };
        if markers.next().is_some() {
            return Err(Error::Invalid("Keep only one chat history marker"));
        }
        if !history.unrestricted() {
            return Err(Error::Invalid(
                "Restore chat history in the prompt editor before sending",
            ));
        }
        Ok(())
    }
    /// Keep disabled names reserved too. Uninstalling a plugin or turning
    /// a tool off and on must never transfer an alias to another action.
    pub fn check_tool_names<'a>(
        &'a self,
        inventory: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let saved = self.tools.keys().filter_map(|k| k.rsplit('/').next());
        let reserved: HashSet<_> = inventory
            .into_iter()
            .chain(saved)
            .chain(["speak"])
            .collect();
        let mut aliases = HashSet::new();
        for (key, setting) in &self.tools {
            let name = setting.model_name.trim();
            if name.is_empty() {
                continue;
            }
            if name.len() > 64
                || !name.bytes().enumerate().all(|(i, b)| {
                    b == b'_'
                        || b.is_ascii_alphabetic()
                        || (i > 0 && (b.is_ascii_digit() || b == b'-'))
                })
            {
                return Err(Error::Invalid(
                    "Use a tool name of up to 64 letters, digits, underscores or hyphens. Start with a letter or underscore.",
                ));
            }
            let canonical = key.rsplit('/').next();
            if name == "speak"
                || (reserved.contains(name) && canonical != Some(name))
                || !aliases.insert(name)
            {
                return Err(Error::Invalid(
                    "That tool name is already in use or reserved",
                ));
            }
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        self.check_variables()?;
        self.check_tool_names([])?;
        let ids: HashSet<_> = self.blocks.iter().map(|b| b.id).collect();
        if ids.len() != self.blocks.len() {
            return Err(Error::Invalid("duplicate block"));
        }
        let groups: HashSet<_> = self
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::Group))
            .map(|b| b.id)
            .collect();
        for b in &self.blocks {
            let o = &b.options;
            if matches!(b.kind, Kind::History { .. }) {
                o.ranges()?;
            } else if o.limit != 0 || !o.hidden_ranges.is_empty() {
                return Err(Error::Invalid("History settings require a history block"));
            }
            if !o.xml.is_empty()
                && (!o.xml.as_bytes()[0].is_ascii_alphabetic()
                    || !o
                        .xml
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-'))
            {
                return Err(Error::Invalid("invalid prompt tag"));
            }
            if !matches!(b.kind, Kind::Instruction { .. })
                && (o.pin.is_some() || o.character || !o.variants.is_empty() || o.local_only)
            {
                return Err(Error::Invalid("expected an instruction"));
            }
            let mut seen = HashSet::new();
            for v in &o.variants {
                if v.provider.trim().is_empty()
                    || v.model.trim().is_empty()
                    || !seen.insert((&v.provider, &v.model))
                {
                    return Err(Error::Invalid("ambiguous or missing variant target"));
                }
            }
            if let Some(id) = b.group
                && (matches!(b.kind, Kind::Group) || !groups.contains(&id))
            {
                return Err(Error::Invalid("missing or nested prompt group"));
            }
        }
        Ok(())
    }
    pub fn move_block(&mut self, id: u32, group: Option<u32>, to: usize) -> Result<()> {
        let mut next = self.clone();
        let from = next
            .blocks
            .iter()
            .position(|b| b.id == id)
            .ok_or(Error::Invalid("unknown block"))?;
        let mut b = next.blocks.remove(from);
        b.group = group;
        next.blocks.insert(to.min(next.blocks.len()), b);
        next.validate()?;
        *self = next;
        Ok(())
    }
    /// Exact targets only. Restricted defaults cannot be sent as fallbacks.
    /// Route resolution precedes trigger recursion, so it uses the same text.
    pub fn for_route(&self, route: &Route) -> Result<(Self, Vec<u32>)> {
        self.validate()?;
        let mut resolved = self.clone();
        let mut fallback = vec![];
        for block in &mut resolved.blocks {
            let Kind::Instruction { text, .. } = &mut block.kind else {
                continue;
            };
            let options = &mut block.options;
            if let Some(index) = options.variant_for(route) {
                let v = &options.variants[index];
                text.clone_from(&v.text);
                options.local_only = v.local_only;
            } else if !options.variants.is_empty() {
                fallback.push(block.id);
            }
            if block.enabled && options.local_only {
                resolved.local_only = true;
            }
            options.variants.clear();
            options.local_only = false;
        }
        route.check(resolved.local_only)?;
        Ok((resolved, fallback))
    }
    pub fn assemble(&self, history: &[Part], live: &Observations) -> Result<Vec<Part>> {
        Ok(self.compile(history, live)?.parts)
    }
    pub(crate) fn compile(&self, history: &[Part], live: &Observations) -> Result<Assembly> {
        self.check_history()?;
        self.validate()?;
        if self
            .blocks
            .iter()
            .any(|b| b.options.local_only || !b.options.variants.is_empty())
        {
            return Err(Error::Invalid("resolve model-specific instructions first"));
        }
        let mut values = live.values.clone();
        values.extend(self.selected_values());
        let eligible = |b: &Block| {
            b.enabled
                && b.require.iter().all(|t| live.tags.contains(t))
                && !b.exclude.iter().any(|t| live.tags.contains(t))
        };
        let groups: HashSet<_> = self
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::Group) && eligible(b))
            .map(|b| b.id)
            .collect();
        let blocks: Vec<_> = self
            .blocks
            .iter()
            .filter(|b| {
                eligible(b)
                    && !matches!(b.kind, Kind::Group | Kind::CharacterMarker)
                    && b.group.is_none_or(|g| groups.contains(&g))
            })
            .collect();
        let triggered = triggers(&blocks, history);
        let mut budget = MAX_PROMPT_BYTES;
        let mut prompts = LivePrompts::default();
        let mut selection = Vec::new();
        let mut parts = vec![];
        for b in blocks {
            if b.condition.is_some() && !triggered.contains(&b.id) {
                continue;
            }
            match &b.kind {
                Kind::Group | Kind::CharacterMarker => unreachable!(),
                Kind::History { welcome } => {
                    if !welcome.trim().is_empty() {
                        parts.push(Part::plain(Role::Assistant, welcome.clone()))
                    }
                    let start = parts.len();
                    parts.extend_from_slice(history);
                    let tag = &b.options.xml;
                    if !tag.is_empty()
                        && let Some(p) = parts[start..]
                            .iter_mut()
                            .rev()
                            .find(|p| p.role == Role::User)
                    {
                        p.text = format!("<{tag}>{}</{tag}>", p.text);
                    }
                }
                Kind::Instruction { role, text } if !text.is_empty() => {
                    let tag = &b.options.xml;
                    let template = if tag.is_empty() {
                        text.clone()
                    } else {
                        format!("<{tag}>\n{text}\n</{tag}>")
                    };
                    let text = expand(&template, &values, &mut budget)?;
                    if !live.sampled.is_empty() && template.contains("{{") {
                        prompts.slots.push((parts.len(), template));
                    }
                    parts.push(Part::plain(*role, text));
                }
                _ => continue,
            }
            selection.push(AppliedPrompt {
                block: b.id,
                variant: None,
            });
        }
        // A steer may reference a variable even if none of the selected
        // instructions did. Keep the accepted bindings for this turn.
        for (key, value) in values {
            if !self.variables.contains_key(&key)
                && let Some(owner) = live.sampled.get(&key)
            {
                prompts.owners.insert(key, *owner);
            } else {
                prompts.fixed.insert(key, value);
            }
        }
        Ok(Assembly {
            parts,
            prompts,
            selection,
        })
    }
}
