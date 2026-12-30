//! The same definitions drive the transmitted schema and local validation.
//! Never authorize by name alone or rebuild a live turn from current settings.
use h_call::{
    prompt::Preset,
    store::{Error, Id, Offered, Result, Store},
};
use h_sdk::{Field, Kind, Tool};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const QUEST: u64 = 1;
pub const VOICE_FX: u64 = 4;
pub fn voice_effect() -> Entry {
    Entry{package:"core".into(),activation:VOICE_FX,spec:Tool{
        name:"voice_fx".into(),description:"Change your voice for the next spoken steps of this conversation. Audio tracks are unaffected.".into(),
        fields:[("preset".into(),Field{description:"Ethereal uses subtle doubles and a long room. Dreamy stereo echoes adds distinct repeats. Off restores the natural voice.".into(),required:true,
            kind:Kind::Choice(h_call::voice_fx::Preset::ALL.map(|p|p.key().into()).into())})].into(),any_of:vec![],replayable:true
    }}
}
#[derive(Clone)]
pub struct Entry {
    pub package: String,
    pub activation: u64,
    pub spec: Tool,
}
impl Entry {
    pub fn key(&self) -> String {
        // Preserve existing preset overrides and global blocks. The ledger
        // still records the actual official package and fresh activation.
        #[cfg(feature = "media")]
        if matches!(self.package.as_str(), "official.audio" | "official.video") {
            return format!("core/{}", self.spec.name);
        }
        format!("{}/{}", self.package, self.spec.name)
    }
}
fn speech() -> Entry {
    Entry{package:"core".into(),activation:0,spec:Tool{
        name:"speak".into(),description:"Say these words to the listener. Use one or more calls, in order, for all spoken dialogue. Put actions between the lines they belong to.".into(),
        fields:[("text".into(),Field{description:"Words to speak, without stage directions.".into(),kind:Kind::Text{max:131_072},required:true})].into(),
        any_of:vec![],replayable:false,
    }}
}
pub fn sidequest() -> Entry {
    Entry{package:"core".into(),activation:QUEST,spec:Tool{
        name:"start_sidequest".into(),description:"Open a focused conversation attached to this reply. It has separate history and a reviewed return checkpoint. Use only when the user wants to start one.".into(),
        fields:[
            ("name".into(),Field{description:"Short title of the new session.".into(),required:true,kind:Kind::Text{max:160}}),
            ("phases".into(),Field{description:"Optional planned phase count.".into(),required:false,kind:Kind::Count}),
            ("totalMsgs".into(),Field{description:"Optional planned message count.".into(),required:false,kind:Kind::Count}),
        ].into(),any_of:vec![],replayable:false,
    }}
}
#[derive(Clone)]
pub struct Offer {
    #[cfg(feature = "media")]
    pub media: crate::player::Guard,
    pub ordered: bool,
    /// Keyed by the exact name on the wire. Values retain the package's
    /// canonical name and the activation that alone may execute the call.
    pub tools: BTreeMap<String, Entry>,
}
impl Offer {
    pub fn freeze(doc: &Preset, ordered: bool, available: Vec<Entry>) -> Result<Self> {
        doc.check_tool_names(available.iter().map(|t| t.spec.name.as_str()))?;
        let mut tools = BTreeMap::new();
        if ordered {
            tools.insert("speak".to_owned(), speech());
        }
        for mut item in available {
            let Some(setting) = doc.tools.get(&item.key()).filter(|v| v.enabled) else {
                continue;
            };
            if !setting.description.trim().is_empty() {
                item.spec.description.clone_from(&setting.description)
            }
            for (k, v) in &setting.fields {
                if !v.trim().is_empty()
                    && let Some(f) = item.spec.fields.get_mut(k)
                {
                    f.description.clone_from(v)
                }
            }
            let name = match setting.model_name.trim() {
                "" => item.spec.name.clone(),
                alias => alias.to_owned(),
            };
            if item.activation == 0
                || !item.spec.valid()
                || name == "speak"
                || item.spec.name == "speak"
                || tools.contains_key(&name)
            {
                return Err(Error::Invalid("Invalid or duplicate tool definition"));
            }
            tools.insert(name, item);
        }
        Ok(Self {
            ordered,
            tools,
            #[cfg(feature = "media")]
            media: Default::default(),
        })
    }
    pub fn accepts(&self, name: &str, v: &Value) -> bool {
        self.tools.get(name).is_some_and(|e| e.spec.accepts(v))
    }
    pub fn definitions(&self, responses: bool) -> Vec<Value> {
        self.tools.iter().map(|(name,e)|{
            let spec=&e.spec;
            let schema=spec.schema();
            if responses{
                json!({"type":"function","name":name,"description":spec.description,"parameters":schema,"strict":false})
            }else{
                json!({"type":"function","function":{"name":name,"description":spec.description,"parameters":schema}})
            }
        }).collect()
    }
    pub fn ledger(&self) -> Offered {
        Offered{generation: Default::default(),
            owners:self.tools.iter().filter(|(_,t)|t.activation!=0).map(|(name,e)|(name.clone(),e.activation)).collect(),
            definitions:Some(json!(self.tools.iter().map(|(name,entry)|json!({"exposed":name, "package":entry.package,"activation":entry.activation,"tool":entry.spec})).collect::<Vec<_>>())),
        }
    }
}

pub struct Repeat {
    pub id: Id,
    pub source: Id,
    pub package: String,
    pub tool: String,
    pub args: Value,
    pub owner: Option<u64>,
}
pub fn repeats(db: &Store, call: Id, reply: Id, active: &[Entry]) -> Result<Vec<Repeat>> {
    let mut latest = BTreeMap::<_, h_call::store::ReplayCandidate>::new();
    db.replay_candidates(call, reply, |action| {
        // Off changes the live mix. It must not replace the last usable
        // mix, even if the effect is currently blocked by the new Preset.
        if action.package == "core"
            && action.tool == "voice_fx"
            && action.arguments["preset"] == "off"
        {
            return;
        }
        let key = (action.package.clone(), action.tool.clone());
        if latest
            .get(&key)
            .is_none_or(|old| (old.reply, old.id) < (action.reply, action.id))
        {
            latest.insert(key, action);
        }
    })?;
    if latest.is_empty() {
        return Ok(vec![]);
    }
    let preset = db
        .setup(call)?
        .filter(|b| !b.retired)
        .map(|b| db.inspect(b.plan.revision))
        .transpose()?;
    let mut entries = vec![];
    for ((package, canonical), item) in latest {
        let allowed = preset
            .as_ref()
            .and_then(|p| p.tools.get(&format!("{package}/{canonical}")))
            .is_some_and(|v| v.enabled);
        let owner = active
            .iter()
            .find(|e| {
                allowed
                    && e.package == package
                    && e.spec.name == canonical
                    && e.spec.replayable
                    && e.spec.accepts(&item.arguments)
            })
            .map(|t| t.activation);
        entries.push(Repeat {
            id: item.id,
            source: item.reply,
            package,
            tool: canonical,
            args: item.arguments,
            owner,
        });
    }
    Ok(entries)
}
