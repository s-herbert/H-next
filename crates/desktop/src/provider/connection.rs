//! A saved connection authorizes one exact model and destination. Credentials
//! can be shared by models on that endpoint, never by other protocols or URLs.
use super::*;
use crate::secrets::{Keys, Secret};
use h_call::{generation::Settings, store::Store};
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    pub route: Route,
    pub ordered: bool,
    pub generation: Settings,
    #[serde(default)]
    pub chat_video: bool,
}
impl Connection {
    fn check(&self) -> Result<()> {
        let r = &self.route;
        r.check(false)?;
        if r.provider.len() > 64
            || !r
                .provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            || r.model.len() > 256
            || r.model.chars().any(char::is_control)
            || r.endpoint.as_str().len() > 900
            || !matches!(
                r.protocol.as_str(),
                "chat" | "responses" | "anthropic" | "gemini" | "openrouter"
            )
            || r.websocket && r.protocol != "responses"
        {
            return Err(Error::Invalid(
                "Check provider ID, protocol, full endpoint and model ID",
            ));
        }
        if r.protocol == "gemini" {
            let method = if r.transport == h_call::prompt::Transport::HttpJson {
                "generateContent"
            } else {
                "streamGenerateContent"
            };
            if !r
                .model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
                || !r
                    .endpoint
                    .path()
                    .ends_with(&format!("/models/{}:{method}", r.model))
            {
                return Err(Error::Invalid(if method == "generateContent" {
                    "Gemini JSON requires a full /models/MODEL:generateContent endpoint matching the model ID"
                } else {
                    "Gemini streaming requires a full /models/MODEL:streamGenerateContent endpoint without a query string"
                }));
            }
        }
        if r.protocol == "anthropic" {
            let g = &self.generation;
            if g.max_tokens.is_none() {
                return Err(Error::Invalid(
                    "Set a maximum output token count for Anthropic Messages",
                ));
            }
            if !g.anthropic_legacy && (g.temperature.is_some() || g.top_p.is_some()) {
                return Err(Error::Invalid(
                    "Remove temperature and Top P, or choose the legacy Messages API for compatible models",
                ));
            }
            if g.temperature.is_some_and(|t| t > 1.)
                || (g.temperature.is_some() && g.top_p.is_some())
            {
                return Err(Error::Invalid(
                    "For legacy Messages choose either temperature (0–1) or Top P",
                ));
            }
        }
        self.generation.check_for(r)
    }
    fn reserved(&self) -> bool {
        matches!(
            self.route.provider.as_str(),
            "unconfigured" | "script" | "loopback" | "loopback-speak"
        )
    }
    pub fn shares_key(&self, other: &Route) -> bool {
        self.route.provider == other.provider
            && self.route.protocol == other.protocol
            && self.route.endpoint == other.endpoint
    }
    pub fn scope(&self) -> String {
        format!(
            "llm/{}/{}/{}",
            self.route.provider, self.route.protocol, self.route.endpoint
        )
    }
    pub fn saved(db: &Store) -> Result<Vec<Self>> {
        Ok(db.preference("connections")?.unwrap_or_default())
    }
    /// Validate and authorize before the controller retires any live
    /// grants. Once a key has changed, retire those grants even if the
    /// subsequent profile write fails.
    pub fn authorize_save(
        &self,
        db: &Store,
        keys: &mut Keys,
        key: Secret,
    ) -> Result<(Vec<Self>, bool)> {
        self.check()?;
        if self.reserved() {
            return Err(Error::Invalid("Choose a different provider ID"));
        }
        let mut list = Self::saved(db)?;
        if !key.is_empty() {
            keys.set(&self.scope(), key)?;
        } else if self.route.endpoint.scheme() == "https" && keys.get(&self.scope())?.is_none() {
            return Err(Error::Invalid(
                "Enter an API key for this provider and destination",
            ));
        }
        let changed = list
            .iter()
            .any(|old| old.route == self.route && old != self);
        list.retain(|v| v.route != self.route);
        list.push(self.clone());
        Ok((list, changed))
    }
    pub fn save(db: &mut Store, list: &[Self]) -> Result<()> {
        db.prefer("connections", &list)
    }
    pub fn forget(&self, db: &mut Store, keys: &mut Keys) -> Result<()> {
        let mut list = Self::saved(db)?;
        list.retain(|v| v.route != self.route);
        if !list.iter().any(|v| v.scope() == self.scope()) {
            keys.remove(&self.scope())?;
        }
        Self::save(db, &list)
    }
    pub fn current(db: &Store, r: &Route) -> Result<Self> {
        let mut cfg = match r.provider.as_str() {
            "script" | "loopback" | "loopback-speak" => {
                r.check(true)?;
                if r.endpoint.scheme() != "http" {
                    return Err(Error::Invalid("Use a loopback HTTP URL"));
                }
                Self {
                    route: r.clone(),
                    ordered: r.provider != "loopback",
                    generation: Default::default(),
                    chat_video: true,
                }
            }
            _ => Self::saved(db)?
                .into_iter()
                .find(|v| v.route == *r)
                .ok_or(Error::Invalid("Choose a saved model or add one in Model"))?,
        };
        let rule = h_call::rewrite::Rules::load(db)?.send;
        cfg.generation.send_rule = (!rule.pattern.is_empty()).then_some(rule);
        cfg.check()?;
        Ok(cfg)
    }
    pub fn authorize(&self, keys: &Keys) -> Result<Access> {
        self.check()?;
        let mut headers = HeaderMap::new();
        if self.route.protocol == "anthropic" {
            let version = if self.generation.anthropic_legacy {
                "2023-06-01"
            } else {
                "2026-10-21"
            };
            headers.insert("anthropic-version", HeaderValue::from_static(version));
        }
        if !self.reserved() {
            if let Some(key) = keys.get(&self.scope())? {
                let (header, token) = match self.route.protocol.as_str() {
                    "anthropic" => ("x-api-key", key),
                    "gemini" => ("x-goog-api-key", key),
                    _ => (
                        "authorization",
                        Secret::new(format!("Bearer {}", key.as_str())),
                    ),
                };
                let mut value = HeaderValue::from_str(token.as_str())
                    .map_err(|_| Error::Invalid("Invalid key"))?;
                value.set_sensitive(true);
                headers.insert(header, value);
            } else if self.route.endpoint.scheme() == "https" {
                return Err(Error::Invalid(
                    "Open Model and enter the API key for this provider",
                ));
            }
        }
        Ok(Access {
            route: self.route.clone(),
            headers,
            chat_video: self.chat_video,
        })
    }
}
#[derive(Clone)]
pub struct Access {
    pub(super) route: Route,
    pub(super) headers: HeaderMap,
    pub(crate) chat_video: bool,
}

pub(super) fn options(body: &mut Value, route: &Route, g: &Settings) {
    if route.protocol == "gemini" {
        use h_call::generation::Threshold;
        let mut params = json!({});
        if let Some(n) = g.max_tokens {
            params["maxOutputTokens"] = json!(n)
        }
        if let Some(t) = g.temperature {
            params["temperature"] = json!(t)
        }
        if let Some(p) = g.top_p {
            params["topP"] = json!(p)
        }
        if let Some(n) = g.presence_penalty {
            params["presencePenalty"] = json!(n);
        }
        if let Some(n) = g.frequency_penalty {
            params["frequencyPenalty"] = json!(n);
        }
        if let Some(level) = &g.effort {
            params["thinkingConfig"] = json!({"thinkingLevel":level.to_uppercase()});
        }
        body["generationConfig"] = params;
        let safety = Threshold::CATEGORIES
            .into_iter()
            .zip(g.safety)
            .filter_map(|((_, category), s)| {
                Some(json!({"category":category,"threshold":s.wire()?}))
            })
            .collect::<Vec<_>>();
        if !safety.is_empty() {
            body["safetySettings"] = Value::Array(safety)
        }
        return;
    }
    if route.protocol == "chat" {
        use h_call::generation::ChatProfile;
        if let Some(enabled) = g.thinking {
            body["thinking"] = json!({"type":if enabled {"enabled"}else{"disabled"}});
        }
        if body["tools"].is_array() {
            if g.chat == ChatProfile::Glm {
                body["tool_stream"] = json!(body["stream"] == true);
            }
            if matches!(
                g.chat,
                ChatProfile::Glm | ChatProfile::DeepSeek | ChatProfile::KimiPositional
            ) {
                body["tool_choice"] = json!("auto");
            }
        }
    }
    let responses = route.protocol == "responses";
    if let Some(policy) = &g.router {
        body["provider"] = policy.wire();
    }
    if let Some(n) = g.max_tokens {
        let key = if responses {
            "max_output_tokens"
        } else if route.protocol == "chat" && g.completion_limit {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[key] = json!(n);
    }
    if let Some(n) = g.temperature {
        body["temperature"] = json!(n)
    }
    if let Some(n) = g.top_p {
        body["top_p"] = json!(n)
    }
    if matches!(route.protocol.as_str(), "chat" | "openrouter") {
        if let Some(n) = g.frequency_penalty {
            body["frequency_penalty"] = json!(n);
        }
        if let Some(n) = g.presence_penalty {
            body["presence_penalty"] = json!(n);
        }
    }
    if route.protocol == "anthropic" {
        if let Some(k) = g.anthropic_top_k {
            body["top_k"] = json!(k);
        }
        if let Some(budget) = g.anthropic_budget {
            body["thinking"] = json!({"type":"enabled","budget_tokens":budget});
        }
    }
    if let Some(level) = &g.effort {
        if route.protocol == "anthropic" {
            body["thinking"] = json!({"type":"adaptive"});
            body["output_config"] = json!({"effort":level});
        } else if responses || route.protocol == "openrouter" {
            body["reasoning"] = json!({"effort":level});
        } else {
            body["reasoning_effort"] = json!(level);
        }
    }
    if responses && (g.effort.is_some() || route.provider.eq_ignore_ascii_case("openai")) {
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    if route.protocol == "chat" && g.stream_usage && body["stream"] == true {
        body["stream_options"] = json!({"include_usage":true});
    }
}
