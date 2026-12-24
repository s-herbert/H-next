//! Data shared by the host and local packages. No access to host handles,
//! renderer objects, devices, database connections or model credentials.
#![forbid(unsafe_code)]
mod package;
pub use package::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub fields: BTreeMap<String, Field>,
    #[serde(default)]
    pub any_of: Vec<String>,
    #[serde(default)]
    pub replayable: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub description: String,
    pub required: bool,
    pub kind: Kind,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Kind {
    Text { max: u32 },
    Count,
    Number { min: f64, max: f64 },
    Choice(Vec<String>),
}

pub fn identifier(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
impl Kind {
    fn valid(&self) -> bool {
        match self {
            Self::Text { max } => (1..=1_048_576).contains(max),
            Self::Count => true,
            Self::Choice(v) => !v.is_empty() && v.len() <= 128 && v.iter().all(|s| identifier(s)),
            Self::Number { min, max } => min.is_finite() && max.is_finite() && min <= max,
        }
    }
    fn accepts(&self, arg: &Value) -> bool {
        match self {
            Self::Text { max } => arg
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= *max as usize),
            Self::Count => arg
                .as_u64()
                .is_some_and(|i| (1..=u32::MAX as u64).contains(&i)),
            Self::Number { min, max } => arg.as_f64().is_some_and(|v| (*min..=*max).contains(&v)),
            Self::Choice(values) => arg.as_str().is_some_and(|s| values.iter().any(|k| k == s)),
        }
    }
    fn schema(&self) -> Value {
        match self {
            Self::Text { max } => json!({"type":"string","minLength":1,"maxLength":max}),
            Self::Count => json!({"type":"integer","minimum":1,"maximum":u32::MAX}),
            Self::Number { min, max } => json!({"type":"number","minimum":min,"maximum":max}),
            Self::Choice(v) => json!({"type":"string","enum":v}),
        }
    }
}
impl Tool {
    pub fn valid(&self) -> bool {
        identifier(&self.name)
            && !self.description.trim().is_empty()
            && self.description.len() <= 8192
            && self.fields.len() <= 32
            && self
                .fields
                .iter()
                .all(|(key, f)| identifier(key) && f.description.len() <= 2048 && f.kind.valid())
            && self.any_of.len() <= self.fields.len()
            && self.any_of.iter().all(|k| self.fields.contains_key(k))
    }
    pub fn accepts(&self, arguments: &Value) -> bool {
        let Some(args) = arguments.as_object() else {
            return false;
        };
        args.keys().all(|key| self.fields.contains_key(key))
            && self.fields.iter().all(|(key, f)| match args.get(key) {
                None => !f.required,
                Some(v) => f.kind.accepts(v),
            })
            && (self.any_of.is_empty() || self.any_of.iter().any(|k| args.contains_key(k)))
    }
    pub fn schema(&self) -> Value {
        let mut required = vec![];
        let mut properties = serde_json::Map::new();
        for (key, field) in &self.fields {
            let mut entry = field.kind.schema();
            entry["description"] = json!(field.description);
            properties.insert(key.clone(), entry);
            if field.required {
                required.push(key);
            }
        }
        let mut schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
        if !self.any_of.is_empty() {
            schema["anyOf"] = json!(
                self.any_of
                    .iter()
                    .map(|s| json!({"required":[s]}))
                    .collect::<Vec<_>>()
            );
        }
        schema
    }
}

#[cfg(test)]
#[test]
fn exact_fields_ranges_and_alternatives() {
    let t = Tool {
        name: "feature".into(),
        description: "Test".into(),
        fields: [
            (
                "baseHz".into(),
                Field {
                    description: "".into(),
                    required: true,
                    kind: Kind::Number { min: 1., max: 20. },
                },
            ),
            (
                "one".into(),
                Field {
                    description: "".into(),
                    required: false,
                    kind: Kind::Count,
                },
            ),
            (
                "two".into(),
                Field {
                    description: "".into(),
                    required: false,
                    kind: Kind::Choice(vec!["off".into()]),
                },
            ),
        ]
        .into(),
        any_of: vec!["one".into(), "two".into()],
        replayable: false,
    };
    assert!(t.valid() && t.accepts(&json!({"baseHz":4,"one":1})));
    assert_eq!(t.schema()["properties"]["baseHz"]["maximum"], 20.);
    for wrong in [
        json!({}),
        json!({"baseHz":4}),
        json!({"baseHz":4,"one":0}),
        json!({"basehz":4,"two":"off"}),
        json!({"baseHz":4,"one":1,"other":true}),
        json!({"baseHz":21,"two":"off"}),
    ] {
        assert!(!t.accepts(&wrong))
    }
}
