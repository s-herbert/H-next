//! Branch-scoped values. No external getters or side effects during resolution.
use super::*;
use crate::prompt::{Kind, Observations, Preset};
/// Rebuilding an entry uses its original parent path. A return contains
/// only the selected sidequest, never inherited text or another checkpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummarySource {
    Launch(Id),
    Entry,
    Return,
}

struct HistoryPolicy<'a>(Option<&'a crate::prompt::Options>);
impl<'a> HistoryPolicy<'a> {
    fn new(doc: &'a Preset) -> Self {
        Self(
            doc.blocks
                .iter()
                .find(|b| matches!(b.kind, Kind::History { .. }))
                .map(|b| &b.options),
        )
    }
    fn limit(&self, pending: bool) -> usize {
        match self.0.map_or(0, |p| p.limit) {
            0 => usize::MAX,
            n => n - usize::from(pending),
        }
    }
    fn visible(&self, items: &mut Vec<ContextItem>) -> Result<()> {
        if let Some(policy) = self.0
            && !policy.hidden_ranges.is_empty()
        {
            let ranges = policy.ranges()?;
            let mut index = 0;
            let mut anchor = false;
            items.retain(|m| match m {
                ContextItem::Line(_) => {
                    anchor = !ranges.iter().any(|r| r.contains(&index));
                    index += 1;
                    anchor
                }
                ContextItem::Checkpoint { .. } => anchor,
                ContextItem::Entry { .. } => true,
            });
        }
        Ok(())
    }
}

impl Store {
    /// A summary is a new transmission. Apply the source conversation's
    /// history policy at the chosen branch point and exclude the current
    /// child's old return, even during regeneration from a later visit.
    pub fn summary_source(&self, call: Id, source: SummarySource) -> Result<Vec<ContextItem>> {
        use SummarySource::*;
        let (owner, tip) = match source {
            Launch(id) => {
                let anchor = self.message(id)?;
                if anchor.conversation != call
                    || anchor.role != Role::Assistant
                    || self.quest_at(id)?.is_some()
                    || self.quest(call)?.is_some()
                {
                    return Err(Error::Invalid("Select a new launch in the parent call"));
                }
                (call, Some(id))
            }
            Entry => {
                let id = self.entry(call)?.anchor;
                (self.message(id)?.conversation, Some(id))
            }
            Return => {
                self.entry(call)?;
                (call, self.selected(call)?)
            }
        };
        let setup = self
            .setup(owner)?
            .filter(|v| !v.retired)
            .ok_or(Error::Invalid(
                "Select a preset for the source conversation",
            ))?;
        let preset = self.inspect(setup.plan.revision)?;
        let policy = HistoryPolicy::new(&preset);
        let mut items = match tip {
            Some(anchor) if source == Entry => {
                self.with_checkpoints(self.path(anchor, policy.limit(false))?, call)?
            }
            None => vec![],
            _ => self.context(owner, tip, policy.limit(false))?,
        };
        policy.visible(&mut items)?;
        if source == Return {
            items.retain(|m|matches!(m,ContextItem::Line(m) if m.conversation==call && !m.text.trim().is_empty()));
        }
        Ok(items)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct QuestPlan {
    pub phases: Option<u32>,
    pub total: Option<u32>,
}
impl QuestPlan {
    pub fn validate(&self, name: &str) -> Result<()> {
        if name.trim().is_empty()
            || name.chars().count() > 160
            || name.chars().any(char::is_control)
        {
            return Err(Error::Invalid("Choose a sidequest name"));
        }
        if self.phases == Some(0) || self.total == Some(0) {
            return Err(Error::Invalid("Use positive whole numbers for the plan"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct Quest {
    pub child: Id,
    pub main: Id,
    pub name: String,
    pub state: QuestState,
    pub plan: QuestPlan,
}

fn idle(ms: i64) -> String {
    let mins = ms.max(0) / 60_000;
    let hours = ms.max(0).saturating_add(1_800_000) / 3_600_000;
    fn amount(n: i64, unit: &str) -> String {
        if n == 1 {
            format!("{} {unit}", if unit == "hour" { "an" } else { "a" })
        } else {
            format!("{n} {unit}s")
        }
    }
    match mins {
        0 => "less than a minute".into(),
        1..60 => amount(mins, "minute"),
        60 => "an hour".into(),
        61..120 => format!("an hour and {}", amount(mins - 60, "minute")),
        _ if hours < 24 => amount(hours, "hour"),
        _ if hours >= 168 => "over a week".into(),
        _ if hours % 24 == 0 => amount(hours / 24, "day"),
        _ => format!(
            "{} and {}",
            amount(hours / 24, "day"),
            amount(hours % 24, "hour")
        ),
    }
}
impl Store {
    pub fn quest(&self, child: Id) -> Result<Option<Quest>> {
        Ok(self.0.query_row(
          "SELECT main,c.title,s.status,s.phases,s.total_msgs FROM sidequest s JOIN conversation c ON s.child=c.id WHERE s.child=?", [child],
          |r|Ok(Quest{child,main:r.get(0)?,name:r.get(1)?,state:match r.get::<_,String>(2)?.as_str(){"active"=>QuestState::Active,"paused"=>QuestState::Paused,_=>QuestState::Ended},
          plan:QuestPlan{phases:r.get(3)?,total:r.get(4)?}})).optional()?)
    }
    pub fn activity(&mut self, request: Id, stamp: i64) -> Result<()> {
        changed(self.0.execute(
            "UPDATE request SET activity_ms=max(coalesce(activity_ms,?1),?1) WHERE id=?2",
            params![stamp, request],
        )?)
    }
    /// Explicit host sampling at send/preview, never while reloading history.
    pub fn local_clock(&self, now_ms: i64) -> Result<(String, String)> {
        let (day, hour, minute): (u32, u32, u32) = self.0.query_row(
            "SELECT CAST(strftime('%w',?1,'unixepoch','localtime') AS INT),
              CAST(strftime('%H',?1,'unixepoch','localtime') AS INT),
              CAST(strftime('%M',?1,'unixepoch','localtime') AS INT)",
            [now_ms / 1000],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let days = [
            "sunday",
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
        ];
        Ok((
            days[day as usize].into(),
            format!(
                "{}:{minute:02} {}",
                (hour + 11) % 12 + 1,
                if hour >= 12 { "pm" } else { "am" }
            ),
        ))
    }
    pub fn call_values(&self, call: Id, base: &Observations) -> Result<Observations> {
        let state = self.call_state(call)?;
        let mut live = base.clone();
        live.tags.extend(
            state
                .tags
                .into_iter()
                .filter(|name| !crate::prompt::observed_tag(name)),
        );
        live.tags.remove("in-sidequest");
        if state.expiry > 0 {
            live.attachment_expiry = state.expiry as usize
        }
        for (name, value) in state.variables {
            live.sampled.remove(&name);
            live.values.insert(name, value);
        }
        if let Some(q) = self.quest(call)? {
            live.tags.insert("in-sidequest".into());
            live.values.insert("sq.name".into(), q.name);
            for (name, v) in [("sq.phases", q.plan.phases), ("sq.totalMsgs", q.plan.total)] {
                live.values
                    .insert(name.into(), v.map(|n| n.to_string()).unwrap_or_default());
            }
        }
        Ok(live)
    }
    pub(super) fn prompt_context(
        &self,
        call: Id,
        parent: Option<Id>,
        doc: &Preset,
        base: &Observations,
        pending: Option<(String, i64)>,
    ) -> Result<(Vec<ContextItem>, Observations)> {
        let mut live = self.call_values(call, base)?;
        let policy = HistoryPolicy::new(doc);
        let mut items = self.context(call, parent, policy.limit(pending.is_some()))?;
        if let Some((text, stamp)) = pending {
            items.push(ContextItem::Line(Message {
                id: -1,
                conversation: call,
                parent,
                role: Role::User,
                speaker: Some("user".into()),
                name: live
                    .values
                    .get("user")
                    .cloned()
                    .unwrap_or_else(|| "You".into()),
                text,
                stamp,
                hidden: false,
                original_date: None,
            }));
        }
        policy.visible(&mut items)?;
        let lines: Vec<_> = items
            .iter()
            .filter_map(|i| match i {
                ContextItem::Line(m) => Some(m),
                _ => None,
            })
            .collect();
        if let Some((idx, last)) = lines
            .iter()
            .enumerate()
            .rfind(|(_, m)| m.role == Role::User)
        {
            let prior = lines[..idx].iter().map(|m| m.id).collect::<Vec<_>>();
            let mut before = lines[..idx]
                .iter()
                .filter(|m| m.stamp != 0 || m.original_date.is_none())
                .filter(|m| m.stamp <= last.stamp)
                .map(|m| m.stamp)
                .max();
            let anchors =
                serde_json::to_string(&prior).map_err(|_| Error::Invalid("Invalid branch IDs"))?;
            let update:Option<i64>=self.0.query_row(
                "SELECT max(q.activity_ms) FROM json_each(?) ids JOIN turn t ON t.reply=ids.value JOIN request q ON q.turn=t.id
                 WHERE q.activity_ms<=?",params![anchors,last.stamp],|r|r.get(0))?;
            before = before.max(update);
            live.values.insert(
                "idle".into(),
                before
                    .map(|t| idle(last.stamp.saturating_sub(t)))
                    .unwrap_or_default(),
            );
            // Only eligible anchors, only child-local selected paths and no
            // later activity. A sibling branch cannot influence this gap.
            let sq:Option<i64>=self.0.query_row(
                "WITH RECURSIVE child(id) AS (
                    SELECT c.selected FROM json_each(?1) j JOIN sidequest s ON s.anchor=j.value
                    JOIN conversation c ON c.id=s.child WHERE s.main=?2
                    UNION ALL SELECT m.parent FROM child d JOIN message m ON m.id=d.id
                )
                SELECT max(max(m.stamp,coalesce(CASE WHEN q.activity_ms<=?3 THEN q.activity_ms END,m.stamp)))
                FROM child d JOIN message m ON m.id=d.id LEFT JOIN turn t ON t.reply=m.id LEFT JOIN request q ON q.turn=t.id
                WHERE NOT m.hidden AND m.stamp<=?3 AND (m.role='user' OR trim(m.body)<>'' OR q.id IS NOT NULL)",
                params![anchors,call,last.stamp],|r|r.get(0))?;
            live.values.insert(
                "idle_sq".into(),
                sq.map(|t| idle(last.stamp.saturating_sub(t)))
                    .unwrap_or_default(),
            );
        }
        Ok((items, live))
    }
    /// Match the context of a send or edit, including the pending user
    /// line's timestamp. The previous user line may be many hours older.
    pub fn resolve_user_text(
        &self,
        call: Id,
        parent: Option<Id>,
        doc: &Preset,
        text: &str,
        base: &Observations,
        stamp: i64,
    ) -> Result<String> {
        if !text.contains("{{") {
            return Ok(text.to_owned());
        }
        let (_, mut live) =
            self.prompt_context(call, parent, doc, base, Some((String::new(), stamp)))?;
        live.values.extend(doc.selected_values());
        crate::prompt::interpolate(text, &live.values)
    }
    pub fn context_values(
        &self,
        call: Id,
        doc: &Preset,
        base: &Observations,
    ) -> Result<Observations> {
        let (_, mut live) = self.prompt_context(call, self.selected(call)?, doc, base, None)?;
        live.values.extend(doc.selected_values());
        Ok(live)
    }
    pub fn shared_prompts(&self) -> Result<Vec<(Id, String)>> {
        // Opening Setup only needs names. Avoid one extra statement and
        // a full prompt deserialization for every entry.
        Ok(self.0.prepare_cached(
            "SELECT p.id,json_extract(p.content,'$.name')
             FROM prompt_revision p JOIN (SELECT max(id) id FROM prompt_revision GROUP BY prompt) head ON p.id=head.id
             ORDER BY p.prompt"
        )?.query_map([],|r| Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
#[test]
fn coarse_idle_time_matches_h() {
    for (minutes, label) in [
        (0, "less than a minute"),
        (1, "a minute"),
        (80, "an hour and 20 minutes"),
        (150, "3 hours"),
        (24 * 60, "a day"),
        (60 * 49, "2 days and an hour"),
        (60 * 169, "over a week"),
    ] {
        assert_eq!(idle(minutes * 60_000), label)
    }
}
