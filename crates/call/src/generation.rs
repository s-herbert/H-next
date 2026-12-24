//! Snapshot only non-secret model options. Prices are optional USD per
//! million tokens. Never substitute a zero for an unreported count.
use crate::store::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod router;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Snapshot of the profile rule at turn admission. No matching or
    /// rewriting happens on a stored conversation or its trigger scans.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_rule: Option<crate::rewrite::Rule>,
    /// Total per model request, including an optional upgrade and response body.
    pub timeout_seconds: Option<u16>,
    pub max_tokens: Option<u32>,
    pub completion_limit: bool,
    pub chat: ChatProfile,
    pub thinking: Option<bool>,
    /// Send descriptive labels in place of media, including on steers.
    /// The original files stay associated with their messages locally.
    pub text_only: bool,
    /// Opt-in for Chat templates that support only one initial system message.
    pub single_system: bool,
    pub anthropic_legacy: bool,
    pub anthropic_cache: bool,
    pub safety: [Threshold; 4],
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic_top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic_budget: Option<u32>,
    pub effort: Option<String>,
    pub stream_usage: bool,
    pub reject: Vec<String>,
    pub prices: Option<Prices>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub router: Option<router::Routing>,
}

/// Explicit wire options for Chat Completions clones. Never infer
/// capabilities or the destination from a user-supplied provider name.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatProfile {
    #[default]
    Standard,
    Automatic,
    Glm,
    DeepSeek,
    KimiPositional,
}
impl ChatProfile {
    pub fn thinking_control(self) -> bool {
        matches!(self, Self::Glm | Self::DeepSeek)
    }
}

/// Each profile begins with the service's safety defaults. Do not copy
/// H's hardcoded thresholds into a new connection.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum Threshold {
    #[default]
    Provider,
    Low,
    Medium,
    High,
    None,
}
impl Threshold {
    pub const CATEGORIES: [(&str, &str); 4] = [
        ("Harassment", "HARM_CATEGORY_HARASSMENT"),
        ("Hate speech", "HARM_CATEGORY_HATE_SPEECH"),
        ("Sexually explicit", "HARM_CATEGORY_SEXUALLY_EXPLICIT"),
        ("Dangerous content", "HARM_CATEGORY_DANGEROUS_CONTENT"),
    ];
    pub fn wire(self) -> Option<&'static str> {
        Some(match self {
            Self::Provider => return None,
            Self::Low => "BLOCK_LOW_AND_ABOVE",
            Self::Medium => "BLOCK_MEDIUM_AND_ABOVE",
            Self::High => "BLOCK_ONLY_HIGH",
            Self::None => "BLOCK_NONE",
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Prices {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Charge {
    Reported { value: f64 },
    CalculatedUsd { value: f64, prices: Prices },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Opening {
    Hold,
    Reject,
    Clear,
}

impl Settings {
    pub const MAX_TIMEOUT_SECONDS: u16 = 3600;
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.timeout_seconds.unwrap_or(90).into())
    }

    pub fn messages_thinking(&self) -> bool {
        self.effort.is_some() || self.anthropic_budget.is_some()
    }
    pub fn supports_penalties(protocol: &str, chat: ChatProfile) -> bool {
        match protocol {
            "gemini" | "openrouter" => true,
            "chat" => matches!(
                chat,
                ChatProfile::Standard | ChatProfile::Automatic | ChatProfile::DeepSeek
            ),
            _ => false,
        }
    }
    pub fn check_for(&self, route: &crate::prompt::Route) -> Result<()> {
        if (self.frequency_penalty.is_some() || self.presence_penalty.is_some())
            && !Self::supports_penalties(&route.protocol, self.chat)
        {
            return Err(Error::Invalid(
                "Remove penalties for this protocol or compatibility mode",
            ));
        }
        if (self.anthropic_top_k.is_some() || self.anthropic_budget.is_some())
            && route.protocol != "anthropic"
        {
            return Err(Error::Invalid(
                "Top K and the manual thinking budget require Messages",
            ));
        }
        if let Some(budget) = self.anthropic_budget {
            if self.effort.is_some() {
                return Err(Error::Invalid(
                    "Choose adaptive effort or a manual thinking budget",
                ));
            }
            if budget < 1024 || self.max_tokens.is_none_or(|max| budget >= max) {
                return Err(Error::Invalid(
                    "Use a thinking budget of at least 1024 and less than Max tokens",
                ));
            }
        }
        if self
            .anthropic_top_k
            .is_some_and(|k| k > 500 || !self.anthropic_legacy || self.messages_thinking())
        {
            return Err(Error::Invalid(
                "Use Top K 0–500 on compatible legacy Messages models without thinking",
            ));
        }
        if route.protocol == "anthropic"
            && self.messages_thinking()
            && (self.temperature.is_some_and(|t| t != 1.) || self.top_p.is_some_and(|p| p < 0.95))
        {
            return Err(Error::Invalid(
                "Omit custom sampling while thinking, or use temperature 1 or Top P 0.95–1 on a compatible legacy model",
            ));
        }
        if self.anthropic_cache && route.protocol != "anthropic" {
            return Err(Error::Invalid("Use Messages for Claude prompt caching"));
        }
        if self.chat != ChatProfile::Standard && route.protocol != "chat" {
            return Err(Error::Invalid(
                "A Chat compatibility setting needs Chat Completions",
            ));
        }
        if let Some(enabled) = self.thinking {
            if !self.chat.thinking_control() {
                return Err(Error::Invalid("Incompatible thinking control"));
            }
            if !enabled {
                if self.effort.is_some() {
                    return Err(Error::Invalid(
                        "Remove reasoning effort before disabling thinking",
                    ));
                }
                if self.chat == ChatProfile::Glm
                    && matches!(
                        route.model.to_ascii_lowercase().as_str(),
                        "glm-5.3" | "glm-5.3-flash" | "glm-5.4"
                    )
                {
                    return Err(Error::Invalid("This GLM model requires thinking"));
                }
            }
        }
        if self.chat == ChatProfile::Glm
            && (self.temperature.is_some_and(|t| t > 1.) || self.top_p.is_some_and(|p| p < 0.01))
        {
            return Err(Error::Invalid("GLM uses temperature 0–1 and top P 0.01–1"));
        }
        if self.single_system && route.protocol != "chat" {
            return Err(Error::Invalid(
                "Only Chat supports combining system instructions",
            ));
        }
        if (route.protocol == "openrouter") != self.router.is_some() {
            return Err(Error::Invalid(
                "OpenRouter settings do not match this destination",
            ));
        }
        self.check()
    }
    pub fn prose(&self) -> Result<Option<crate::rewrite::Compiled>> {
        self.send_rule
            .as_ref()
            .map(|r| r.compile())
            .transpose()
            .map(Option::flatten)
    }
    pub fn check(&self) -> Result<()> {
        self.prose()?;
        if let Some(policy) = &self.router {
            policy.check()?;
        }
        if self
            .timeout_seconds
            .is_some_and(|n| !(1..=Self::MAX_TIMEOUT_SECONDS).contains(&n))
        {
            return Err(Error::Invalid("Request timeout must be 1–3600 seconds"));
        }
        if self.max_tokens == Some(0)
            || self.temperature.is_some_and(|n| !(0.0..=2.).contains(&n))
            || self.top_p.is_some_and(|n| !(0.0..=1.).contains(&n))
            || [self.frequency_penalty, self.presence_penalty]
                .into_iter()
                .flatten()
                .any(|n| !(-2.0..=2.).contains(&n))
            || self.effort.as_deref().is_some_and(|v| {
                v.is_empty()
                    || v.len() > 32
                    || !v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            || self.reject.len() > 64
            || self
                .reject
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 256)
            || self.prices.is_some_and(|p| {
                [Some(p.input), Some(p.output), p.cache_read, p.cache_write]
                    .into_iter()
                    .flatten()
                    .any(|n| !(0.0..=1e9).contains(&n))
            })
        {
            return Err(Error::Invalid(
                "Check sampling, rejection rules, token limit and prices",
            ));
        }
        Ok(())
    }
    /// Withhold a possible match before *any* caption, voice or action.
    /// A shorter complete answer is allowed.
    pub fn opening(&self, text: &str) -> Opening {
        if self.reject.is_empty() {
            return Opening::Clear;
        }
        let prefix = text
            .trim_start()
            .chars()
            .take(257)
            .collect::<String>()
            .to_lowercase();
        let mut result = Opening::Clear;
        for pat in &self.reject {
            let key = pat.trim_start().to_lowercase();
            if prefix.starts_with(&key) {
                return Opening::Reject;
            }
            if key.starts_with(&prefix) {
                result = Opening::Hold
            }
        }
        result
    }
    pub fn charge(&self, protocol: &str, usage: &Value) -> Option<Charge> {
        if let Some(value) = usage["cost"].as_f64().filter(|v| v.is_finite() && *v >= 0.) {
            return Some(Charge::Reported { value });
        }
        let p = self.prices?;
        let read = |key: &str| usage[key].as_u64();
        let (input, out, cache, write) = match protocol {
            "chat" | "openrouter" => (
                read("prompt_tokens")?,
                read("completion_tokens")?,
                usage["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .or_else(|| read("prompt_cache_hit_tokens"))
                    .unwrap_or_default(),
                0,
            ),
            "responses" => (
                read("input_tokens")?,
                read("output_tokens")?,
                usage["input_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or_default(),
                0,
            ),
            "gemini" => (
                read("promptTokenCount")?
                    .checked_add(read("toolUsePromptTokenCount").unwrap_or(0))?,
                read("candidatesTokenCount")?
                    .checked_add(read("thoughtsTokenCount").unwrap_or(0))?,
                read("cachedContentTokenCount").unwrap_or_default(),
                0,
            ),
            "anthropic" => (
                read("input_tokens")?,
                read("output_tokens")?,
                read("cache_read_input_tokens").unwrap_or_default(),
                read("cache_creation_input_tokens").unwrap_or_default(),
            ),
            _ => return None,
        };
        // Anthropic separates cache reads and writes from the input count.
        // Other adapters include cached tokens in the input count.
        let fresh = if protocol == "anthropic" {
            input
        } else {
            input.checked_sub(cache)?
        };
        let mut total = fresh as f64 * p.input + out as f64 * p.output;
        if cache > 0 {
            total += cache as f64 * p.cache_read?
        }
        if write > 0 {
            total += write as f64 * p.cache_write?
        }
        Some(Charge::CalculatedUsd {
            value: total / 1_000_000.,
            prices: p,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn ambiguous_prefix_is_held_but_a_mismatch_releases_it() {
        let s = Settings {
            reject: vec!["skip me".into(), "skip this".into()],
            ..Default::default()
        };
        assert_eq!(s.opening("  Skip "), Opening::Hold);
        assert_eq!(s.opening(" \n sKiP ME right now"), Opening::Reject);
        assert_eq!(s.opening("skip one"), Opening::Clear);
    }
    #[test]
    fn cache_and_reasoning_are_only_charged_once() {
        let mut p = Prices {
            input: 3.,
            output: 15.,
            cache_read: Some(0.3),
            cache_write: Some(4.),
        };
        let mut s = Settings {
            prices: Some(p),
            ..Default::default()
        };
        let c = json!({"prompt_tokens":120,"completion_tokens":10,"prompt_tokens_details":{"cached_tokens":100},"completion_tokens_details":{"reasoning_tokens":4}});
        let r = json!({"input_tokens":120,"output_tokens":10,"input_tokens_details":{"cached_tokens":100}});
        let a = json!({"input_tokens":20,"output_tokens":10,"cache_read_input_tokens":100});
        for (kind, usage) in [("chat", &c), ("responses", &r), ("anthropic", &a)] {
            assert_eq!(
                s.charge(kind, usage),
                Some(Charge::CalculatedUsd {
                    value: 0.00024,
                    prices: p
                })
            );
        }
        p.cache_read = None;
        s.prices = Some(p);
        assert_eq!(s.charge("chat", &c), None);
        assert_eq!(s.charge("chat", &json!({"completion_tokens":0})), None);
        assert_eq!(
            s.charge("chat", &json!({"cost":0})),
            Some(Charge::Reported { value: 0.0 })
        );
    }
}
