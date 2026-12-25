//! An explicit, tool-free summary is billable even if the user never
//! accepts it. Keep these receipts out of model context and the chat tree.
use super::{
    turns::{decode, encode},
    *,
};
use crate::{
    chat::{Response, Terminal},
    generation::{Charge, Settings},
    prompt::Route,
};
use serde_json::Value;

#[derive(Debug)]
pub struct SummaryReceipt {
    pub id: Id,
    pub anchor: Option<Id>,
    pub direction: String,
    pub stamp: i64,
    pub revision: Id,
    pub route: Route,
    pub state: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub usage: Option<Value>,
    pub charge: Option<Charge>,
}

/// A retryable receipt owns no model request, private continuation or
/// draft. The editor can show or discard the draft independently.
pub struct PendingSummary {
    id: Id,
    terminal: Terminal,
    provider: Option<String>,
    model: Option<String>,
    usage: Option<Value>,
}
impl PendingSummary {
    pub fn new(id: Id, result: &Response) -> Self {
        Self {
            id,
            terminal: result.terminal(),
            provider: result.provider.clone(),
            model: result.model.clone(),
            usage: result.usage.clone(),
        }
    }
}

impl Store {
    pub fn begin_summary(
        &mut self,
        call: Id,
        source: SummarySource,
        plan: &Plan,
        generation: &Settings,
        stamp: i64,
    ) -> Result<Id> {
        let (direction, anchor) = match source {
            SummarySource::Launch(anchor) => {
                let item = self.message(anchor)?;
                if item.conversation != call || item.role != Role::Assistant {
                    return Err(Error::Invalid("Wrong summary anchor"));
                }
                ("entry", anchor)
            }
            SummarySource::Entry => ("entry", self.entry(call)?.anchor),
            SummarySource::Return => ("return", self.entry(call)?.anchor),
        };
        let active = self
            .setup(call)?
            .filter(|b| {
                !b.retired && b.plan.route == plan.route && b.plan.revision == plan.revision
            })
            .ok_or(Error::Invalid("The summary destination changed"))?;
        self.inspect(active.plan.revision)?
            .for_route(&active.plan.route)?;
        generation.check_for(&plan.route)?;
        self.0.execute("INSERT INTO summary_request(conversation,anchor,direction,stamp,revision,route,generation)
            VALUES(?,?,?,?,?,?,?)",params![call,anchor,direction,stamp,plan.revision,encode(&plan.route)?,encode(generation)?])?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn finish_summary(&mut self, id: Id, result: &Response) -> Result<()> {
        self.save_summary_receipt(&PendingSummary::new(id, result))
    }

    pub fn save_summary_receipt(&mut self, result: &PendingSummary) -> Result<()> {
        let id = result.id;
        let (protocol,settings):(String,String)=self.0.query_row(
            "SELECT json_extract(route,'$.protocol'),generation FROM summary_request WHERE id=? AND state='running'",
            [id],|r|Ok((r.get(0)?,r.get(1)?))
        ).optional()?.ok_or(Error::Invalid("Stale summary response"))?;
        let generation: Settings = decode(&settings)?;
        let charge = result
            .usage
            .as_ref()
            .and_then(|u| generation.charge(&protocol, u));
        let state = format!("{:?}", result.terminal).to_lowercase();
        changed(self.0.execute(
            "UPDATE summary_request SET state=?,provider=?,model=?,usage=?,charge=?
            WHERE id=? AND state='running'",
            params![
                state,
                result.provider,
                result.model,
                result.usage.as_ref().map(Value::to_string),
                charge.as_ref().map(encode).transpose()?,
                id
            ],
        )?)
    }

    /// Newest first, one bounded page for the selected conversation.
    pub fn summary_receipts(&self, call: Id, before: Option<Id>) -> Result<Vec<SummaryReceipt>> {
        let mut stmt = self.0.prepare_cached(
            "SELECT id,anchor,direction,stamp,revision,route,state,provider,model,usage,charge
            FROM summary_request WHERE conversation=? AND id<? ORDER BY id DESC LIMIT 25",
        )?;
        let mut rows = stmt.query(params![call, before.unwrap_or(i64::MAX)])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let usage: Option<String> = r.get(9)?;
            let charge: Option<String> = r.get(10)?;
            out.push(SummaryReceipt {
                id: r.get(0)?,
                anchor: r.get(1)?,
                direction: r.get(2)?,
                stamp: r.get(3)?,
                revision: r.get(4)?,
                route: decode(&r.get::<_, String>(5)?)?,
                state: r.get(6)?,
                provider: r.get(7)?,
                model: r.get(8)?,
                usage: usage.as_deref().map(decode).transpose()?,
                charge: charge.as_deref().map(decode).transpose()?,
            })
        }
        Ok(out)
    }
}
