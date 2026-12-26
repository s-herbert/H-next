//! Local starting choices, based on H's provider lists. No key or network
//! access is needed to browse these. A saved route is only recognized if
//! its identity, protocol AND destination match. Names alone are untrusted.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    OpenAI,
    Claude,
    Gemini,
    Grok,
    DeepSeek,
    Kimi,
    Glm,
    Meta,
    OpenRouter,
    Ollama,
    Studio,
    Custom,
}

#[derive(Clone, Copy)]
pub(super) struct Spec {
    pub label: &'static str,
    pub id: &'static str,
    pub protocol: &'static str,
    pub address: &'static str,
    pub models: &'static [(&'static str, &'static str)],
}

use Service::*;
pub(super) const SERVICES: &[Service] = &[
    OpenAI, Claude, Gemini, Grok, DeepSeek, Kimi, Glm, Meta, OpenRouter, Ollama, Studio, Custom,
];

impl std::fmt::Display for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.spec().label)
    }
}

impl Service {
    pub(super) fn spec(self) -> Spec {
        let (label, id, protocol, address, models): (_, _, _, _, &[(&str, &str)]) = match self {
            OpenAI => (
                "OpenAI  ·  ChatGPT models",
                "openai",
                "responses",
                "https://api.openai.com/v1/responses",
                &[
                    ("gpt-6.3-astra", "GPT-6.3 Astra"),
                    ("gpt-6-astra", "GPT-6 Astra"),
                    ("gpt-5.6-sol", "GPT-5.6 Sol"),
                    ("gpt-5.6-terra", "GPT-5.6 Terra"),
                    ("gpt-5.4", "GPT-5.4"),
                    ("gpt-5.4-mini", "GPT-5.4 mini"),
                    ("gpt-5.4-nano", "GPT-5.4 nano"),
                ],
            ),
            Claude => (
                "Claude  ·  Anthropic",
                "claude",
                "anthropic",
                "https://api.anthropic.com/v1/messages",
                &[
                    ("claude-fable-5-1", "Claude Fable 5.1"),
                    ("claude-fable-5", "Claude Fable 5"),
                    ("claude-opus-5-5", "Claude Opus 5.5"),
                    ("claude-opus-5", "Claude Opus 5"),
                    ("claude-sonnet-5", "Claude Sonnet 5"),
                    ("claude-haiku-4-5", "Claude Haiku 4.5"),
                    ("claude-opus-4-8", "Claude Opus 4.8"),
                    ("claude-opus-4-7", "Claude Opus 4.7"),
                    ("claude-opus-4-6", "Claude Opus 4.6"),
                    ("claude-opus-4-5-20251101", "Claude Opus 4.5"),
                    ("claude-sonnet-4-6", "Claude Sonnet 4.6"),
                    ("claude-sonnet-4-5-20250929", "Claude Sonnet 4.5"),
                ],
            ),
            Gemini => (
                "Gemini  ·  Google",
                "gemini",
                "gemini",
                "https://generativelanguage.googleapis.com/v1beta/models/",
                &[
                    ("gemini-4-carbon", "Gemini 4 Carbon"),
                    ("gemini-4-neon", "Gemini 4 Neon"),
                    ("gemini-4-argon", "Gemini 4 Argon"),
                    ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
                    ("gemini-3.8-flash", "Gemini 3.8 Flash"),
                    ("gemini-3.6-flash", "Gemini 3.6 Flash"),
                    ("gemini-3.5-flash", "Gemini 3.5 Flash"),
                    ("gemini-3.1-pro-preview", "Gemini 3.1 Pro Preview"),
                    ("gemini-3.1-flash-lite", "Gemini 3.1 Flash Lite"),
                    ("gemini-3-flash-preview", "Gemini 3 Flash Preview"),
                ],
            ),
            Grok => (
                "Grok  ·  xAI",
                "grok",
                "chat",
                "https://api.x.ai/v1/chat/completions",
                &[
                    ("grok-4.6", "Grok 4.6"),
                    ("grok-4.5", "Grok 4.5"),
                    ("grok-4-1-fast-reasoning", "Grok 4.1 Fast Reasoning"),
                    ("grok-4-1-fast-non-reasoning", "Grok 4.1 Fast Non-Reasoning"),
                ],
            ),
            DeepSeek => (
                "DeepSeek",
                "deepseek",
                "chat",
                "https://api.deepseek.com/chat/completions",
                &[
                    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
                    ("deepseek-v4-flash", "DeepSeek V4 Flash"),
                ],
            ),
            Kimi => (
                "Kimi  ·  Moonshot",
                "moonshot",
                "chat",
                "https://api.moonshot.ai/v1/chat/completions",
                &[
                    ("kimi-k3", "Kimi K3"),
                    ("kimi-k2.6", "Kimi K2.6"),
                    ("kimi-k2.5", "Kimi K2.5"),
                    ("kimi-k2-thinking", "Kimi K2 Thinking"),
                    ("kimi-k2-0905-preview", "Kimi K2 Preview"),
                ],
            ),
            Glm => (
                "GLM  ·  Z.ai",
                "glm",
                "chat",
                "https://api.z.ai/api/paas/v4/chat/completions",
                &[
                    ("glm-5.3", "GLM 5.3"),
                    ("glm-5.2", "GLM 5.2"),
                    ("glm-5.1", "GLM 5.1"),
                    ("glm-5-turbo", "GLM 5 Turbo"),
                    ("glm-5", "GLM 5"),
                    ("glm-4.7", "GLM 4.7"),
                    ("glm-4.7-flash", "GLM 4.7 Flash"),
                ],
            ),
            Meta => (
                "Meta",
                "meta",
                "responses",
                "https://api.meta.ai/v1/responses",
                &[
                    ("muse-spark-1.3", "Muse Spark 1.3"),
                    ("muse-spark-1.2", "Muse Spark 1.2"),
                    ("muse-spark-1.1", "Muse Spark 1.1"),
                ],
            ),
            OpenRouter => ("OpenRouter", "openrouter", "openrouter", ENDPOINT, &[]),
            Ollama => (
                "Ollama  ·  Local",
                "ollama",
                "chat",
                "http://127.0.0.1:11434/v1/chat/completions",
                &[],
            ),
            Studio => (
                "LM Studio  ·  Local",
                "lmstudio",
                "chat",
                "http://127.0.0.1:1234/v1/chat/completions",
                &[],
            ),
            Custom => ("Custom provider", "", "chat", "", &[]),
        };
        Spec {
            label,
            id,
            protocol,
            address,
            models,
        }
    }

    pub(super) fn endpoint(self, model: &str, method: Transport) -> String {
        let base = self.spec().address;
        if self != Gemini {
            return base.into();
        }
        let operation = if method == Transport::HttpJson {
            "generateContent"
        } else {
            "streamGenerateContent"
        };
        format!("{base}{model}:{operation}")
    }

    pub(super) fn recognize(route: &Route) -> Self {
        SERVICES
            .iter()
            .copied()
            .find(|s| {
                let spec = s.spec();
                *s != Custom
                    && spec.id == route.provider
                    && spec.protocol == route.protocol
                    && s.endpoint(&route.model, route.transport) == route.endpoint.as_str()
            })
            .unwrap_or(Custom)
    }

    pub(super) fn name(self, model: &str) -> &str {
        self.spec()
            .models
            .iter()
            .find_map(|&(id, label)| (model == id).then_some(label))
            .unwrap_or(model)
    }

    pub(super) fn effort(self, model: &str) -> &'static [&'static str] {
        if !self.spec().models.iter().any(|&(id, _)| id == model) {
            return &[];
        }
        match self {
            Claude if model.contains("haiku") || model.contains("-4-5") => &[],
            Claude if model.ends_with("-4-6") => &["low", "medium", "high", "max"],
            Claude | OpenAI if !model.starts_with("gpt-5.4") => {
                &["low", "medium", "high", "xhigh", "max"]
            }
            OpenAI => &["low", "medium", "high", "xhigh"],
            Meta => &["minimal", "low", "medium", "high", "xhigh"],
            Gemini if matches!(model, "gemini-4-hydrogen" | "gemini-4-neon") => {
                &["low", "medium", "high", "xhigh"]
            }
            Gemini
                if matches!(
                    model,
                    "gemini-3.6-flash"
                        | "gemini-3.5-flash"
                        | "gemini-3.1-flash-lite"
                        | "gemini-3-flash-preview"
                ) =>
            {
                &["minimal", "low", "medium", "high"]
            }
            Gemini => &["low", "medium", "high"],
            _ => &[],
        }
    }
}
