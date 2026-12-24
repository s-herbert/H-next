//! Authorize a model separately from applying it to the next turn.
use super::*;
use crate::provider::catalog::{Directory, Lookup, local_url};
use crate::{provider::Connection, secrets::Secret};
use h_call::generation::{
    ChatProfile, Prices, Settings, Threshold,
    router::{Capabilities, ENDPOINT, Routing},
};
use iced_widget::{checkbox, column};

#[derive(Clone, Copy, Debug)]
pub enum Field {
    Provider,
    Destination,
    Model,
    Tokens,
    Temperature,
    TopP,
    Effort,
    InputRate,
    OutputRate,
    CacheRead,
    CacheWrite,
    Reject,
    Timeout,
    Frequency,
    Presence,
    TopK,
    Budget,
}
#[derive(Clone, Debug)]
pub enum Control {
    Set(Field, String),
    Key(sound::Field),
    Protocol(&'static str),
    Transport(Transport),
    Plain(bool),
    TextOnly(bool),
    Video(bool),
    Usage(bool),
    Modern(bool),
    Legacy(bool),
    PromptCache(bool),
    Safety(usize, Threshold),
    LoadCatalog,
    Ollama,
    SingleSystem(bool),
    Profile(ChatProfile),
    Thinking(Option<bool>),
    Filter(String),
    Pick(String),
    CopyRates(String),
    Upstreams(String),
    Zdr(bool),
    Edit(usize),
    Apply(usize),
    Forget(usize),
    Confirm(usize),
    Save,
    New,
}
#[derive(Default)]
pub(super) struct Panel {
    pub list: Vec<Connection>,
    fields: [String; Field::Budget as usize + 1],
    protocol: &'static str,
    transport: Transport,
    plain: bool,
    text_only: bool,
    video: bool,
    usage: bool,
    modern: bool,
    single_system: bool,
    chat: ChatProfile,
    thinking: Option<bool>,
    legacy: bool,
    cache: bool,
    safety: [Threshold; 4],
    key: Secret,
    confirm: Option<usize>,
    lookup: Option<Lookup>,
    directory: Directory,
    query: String,
    upstreams: String,
    zdr: bool,
    capabilities: Option<Capabilities>,
}
fn field(v: Option<impl ToString>) -> String {
    v.map(|n| n.to_string()).unwrap_or_default()
}
fn parse<V: std::str::FromStr>(val: &str) -> Result<Option<V>> {
    if val.trim().is_empty() {
        return Ok(None);
    }
    val.trim()
        .parse()
        .map(Some)
        .map_err(|_| Error::Invalid("Enter numbers or leave fields empty"))
}
impl Panel {
    fn form(&self) -> Result<Connection> {
        use Field::*;
        let value = |f: Field| self.fields[f as usize].trim();
        let prices = if [InputRate, OutputRate, CacheRead, CacheWrite]
            .iter()
            .all(|&f| value(f).is_empty())
        {
            None
        } else {
            let missing = Error::Invalid("Set input and output prices together");
            Some(Prices {
                input: parse(value(InputRate))?.ok_or(missing)?,
                output: parse(value(OutputRate))?.ok_or(Error::Invalid("Missing output price"))?,
                cache_read: parse(value(CacheRead))?,
                cache_write: parse(value(CacheWrite))?,
            })
        };
        let protocol = self.protocol();
        let penalty = |f| {
            if Settings::supports_penalties(protocol, self.chat) {
                parse(value(f))
            } else {
                Ok(None)
            }
        };
        let route = Route {
            provider: value(Provider).into(),
            model: value(Model).into(),
            protocol: protocol.into(),
            endpoint: value(Destination)
                .parse()
                .map_err(|_| Error::Invalid("Enter the full endpoint URL"))?,
            transport: self.transport,
            websocket: protocol == "responses" && self.transport == Transport::Auto,
        };
        Ok(Connection {
            route,
            ordered: !self.plain,
            chat_video: self.video,
            generation: Settings {
                send_rule: None,
                text_only: self.text_only,
                router: (protocol == "openrouter").then(|| Routing {
                    providers: if self.upstreams.trim().is_empty() {
                        Vec::new()
                    } else {
                        self.upstreams
                            .split(',')
                            .map(|s| s.trim().to_owned())
                            .collect()
                    },
                    zdr: self.zdr,
                    capabilities: self.capabilities,
                }),
                max_tokens: parse(value(Tokens))?,
                timeout_seconds: parse(value(Timeout))?,
                temperature: parse(value(Temperature))?,
                top_p: parse(value(TopP))?,
                frequency_penalty: penalty(Frequency)?,
                presence_penalty: penalty(Presence)?,
                anthropic_top_k: if protocol == "anthropic" && self.legacy {
                    parse(value(TopK))?
                } else {
                    None
                },
                anthropic_budget: if protocol == "anthropic" {
                    parse(value(Budget))?
                } else {
                    None
                },
                completion_limit: protocol == "chat" && self.modern,
                single_system: protocol == "chat" && self.single_system,
                chat: if protocol == "chat" {
                    self.chat
                } else {
                    ChatProfile::Standard
                },
                thinking: if protocol == "chat" && self.chat.thinking_control() {
                    self.thinking
                } else {
                    None
                },
                safety: if protocol == "gemini" {
                    self.safety
                } else {
                    Default::default()
                },
                anthropic_legacy: protocol == "anthropic" && self.legacy,
                anthropic_cache: protocol == "anthropic" && self.cache,
                effort: (!value(Effort).is_empty()).then(|| value(Effort).into()),
                stream_usage: protocol == "chat" && self.usage,
                prices,
                reject: value(Reject)
                    .split('|')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
        })
    }
    fn protocol(&self) -> &'static str {
        if self.protocol.is_empty() {
            "chat"
        } else {
            self.protocol
        }
    }
    pub(super) fn looking_up(&self) -> bool {
        self.lookup.is_some()
    }
    pub(super) fn poll(&mut self) {
        if let Some(dir) = self.lookup.as_mut().and_then(Lookup::poll) {
            self.directory = dir;
            self.lookup = None;
        }
    }
    fn rates(&mut self, prices: Option<Prices>) {
        use Field::*;
        self.fields[InputRate as usize] = field(prices.map(|p| p.input));
        self.fields[OutputRate as usize] = field(prices.map(|p| p.output));
        self.fields[CacheRead as usize] = field(prices.and_then(|p| p.cache_read));
        self.fields[CacheWrite as usize] = field(prices.and_then(|p| p.cache_write));
    }
    fn pick(&mut self, id: &str) -> Result<()> {
        let model = self.listed(id)?;
        let cap = model.capabilities;
        if self.fields[Field::Model as usize] != id {
            self.rates(None);
        }
        self.fields[Field::Model as usize] = id.to_owned();
        self.capabilities = cap;
        self.video = cap.is_some_and(|c| c.video);
        self.query = id.to_owned();
        Ok(())
    }
    fn local_catalog(&self) -> bool {
        matches!(self.protocol(), "chat" | "responses")
            && local_url(&self.fields[Field::Destination as usize]).is_some()
    }
    fn listed(&self, id: &str) -> Result<&crate::provider::catalog::Model> {
        if (self.protocol() == "openrouter" || self.local_catalog())
            && let Some(model) = self.directory.models.iter().find(|m| m.id == id)
        {
            return Ok(model);
        }
        Err(Error::Invalid("Refresh the model list"))
    }
    pub fn clear(&mut self) {
        self.lookup = None;
        if self.protocol() != "openrouter" {
            self.directory = Directory::default();
            self.query.clear();
        }
        self.key = Secret::default();
        self.confirm = None;
    }
    fn get(&self, index: usize) -> Result<&Connection> {
        self.list
            .get(index)
            .ok_or(Error::Invalid("Model selection changed"))
    }
    fn edit(&mut self, i: usize) -> Result<()> {
        let c = self.get(i)?.clone();
        let g = c.generation;
        self.clear();
        self.protocol = match c.route.protocol.as_str() {
            "responses" => "responses",
            "anthropic" => "anthropic",
            "gemini" => "gemini",
            "openrouter" => "openrouter",
            _ => "chat",
        };
        self.transport = c.route.transport;
        self.plain = !c.ordered;
        self.text_only = g.text_only;
        self.video = c.chat_video;
        self.usage = g.stream_usage;
        self.modern = g.completion_limit;
        self.single_system = g.single_system;
        self.chat = g.chat;
        self.thinking = g.thinking;
        self.legacy = g.anthropic_legacy;
        self.cache = g.anthropic_cache;
        self.safety = g.safety;
        let policy = g.router.unwrap_or_default();
        self.query.clear();
        self.zdr = policy.zdr;
        self.upstreams = policy.providers.join(", ");
        self.capabilities = policy.capabilities;
        self.fields = [
            c.route.provider,
            c.route.endpoint.to_string(),
            c.route.model,
            field(g.max_tokens),
            field(g.temperature),
            field(g.top_p),
            g.effort.unwrap_or_default(),
            field(g.prices.map(|v| v.input)),
            field(g.prices.map(|v| v.output)),
            field(g.prices.and_then(|v| v.cache_read)),
            field(g.prices.and_then(|v| v.cache_write)),
            g.reject.join(" | "),
            field(g.timeout_seconds),
            field(g.frequency_penalty),
            field(g.presence_penalty),
            field(g.anthropic_top_k),
            field(g.anthropic_budget),
        ];
        Ok(())
    }
}
impl Scratch {
    pub(super) fn connection(&mut self, action: Control) -> Result<()> {
        use Control::*;
        let panel = &mut self.connections;
        match action {
            Set(f, v) => {
                if matches!(f, Field::Provider | Field::Destination) {
                    panel.clear()
                }
                if panel.protocol() == "openrouter" {
                    if matches!(f, Field::Provider | Field::Destination) {
                        return Err(Error::Invalid("OpenRouter uses a fixed gateway address"));
                    }
                    if matches!(f, Field::Model) && panel.fields[f as usize] != v {
                        panel.capabilities = None;
                        panel.rates(None);
                        panel.video = false;
                    }
                }
                panel.fields[f as usize] = v;
            }
            Key(key) => panel.key = key.0,
            Protocol(p) => {
                panel.clear();
                if panel.protocol() != p && (p == "openrouter" || panel.protocol() == "openrouter")
                {
                    *panel = Panel {
                        list: std::mem::take(&mut panel.list),
                        ..Default::default()
                    };
                    if p == "openrouter" {
                        panel.fields[Field::Provider as usize] = p.into();
                        panel.fields[Field::Destination as usize] = ENDPOINT.into();
                    }
                }
                panel.protocol = p;
            }
            Ollama => {
                *panel = Panel {
                    list: std::mem::take(&mut panel.list),
                    protocol: "chat",
                    single_system: true,
                    ..Default::default()
                };
                panel.fields[Field::Provider as usize] = "ollama".into();
                panel.fields[Field::Destination as usize] =
                    "http://127.0.0.1:11434/v1/chat/completions".into();
            }
            SingleSystem(combine) => panel.single_system = combine,
            Profile(chat) => {
                panel.chat = chat;
                panel.thinking = None;
            }
            Thinking(value) => panel.thinking = value,
            LoadCatalog => {
                if panel.lookup.take().is_none() {
                    panel.lookup = Some(if panel.protocol() == "openrouter" {
                        self.db.run(|h| h.model_choices())?
                    } else if panel.local_catalog() {
                        let url = panel.fields[Field::Destination as usize].clone();
                        self.db.run(move |h| h.local_models(&url))?
                    } else {
                        return Err(Error::Invalid(
                            "Select OpenRouter or a supported loopback URL",
                        ));
                    });
                    panel.directory = Directory::default();
                }
            }
            Filter(v) => panel.query = v,
            Pick(id) => panel.pick(&id)?,
            CopyRates(id) => {
                if panel.fields[Field::Model as usize] != id {
                    return Err(Error::Invalid("Model selection changed"));
                }
                let price = panel
                    .listed(&id)?
                    .prices
                    .ok_or(Error::Invalid("No rates listed"))?;
                panel.rates(Some(price));
            }
            Upstreams(v) => panel.upstreams = v,
            Zdr(v) => panel.zdr = v,
            Transport(t) => panel.transport = t,
            Plain(v) => panel.plain = v,
            TextOnly(v) => panel.text_only = v,
            Video(v) => panel.video = v,
            Usage(v) => panel.usage = v,
            Modern(v) => panel.modern = v,
            Legacy(v) => panel.legacy = v,
            PromptCache(v) => panel.cache = v,
            Safety(i, v) => {
                if let Some(current) = panel.safety.get_mut(i) {
                    *current = v
                }
            }
            New => {
                *panel = Panel {
                    list: std::mem::take(&mut panel.list),
                    ..Default::default()
                }
            }
            Edit(i) => panel.edit(i)?,
            Apply(i) => {
                let mut plan = self.active.plan.clone();
                plan.route = panel.get(i)?.route.clone();
                self.db.bind(self.active.call, &plan)?;
                self.active.plan = plan;
                self.active.status = "Applied for next turn".into();
                self.active.preview = Default::default();
                panel.clear();
                self.refresh_fallback()?;
            }
            Save => {
                let conn = panel.form()?;
                // A validation error leaves the key in this secure field.
                // Changing destination, closing or success clears it.
                let key = panel.key.clone();
                panel.list = self.db.run(move |e| {
                    e.configure(conn, key)?;
                    Connection::saved(&e.db)
                })?;
                panel.clear();
                self.active.status = "Connection saved. Select Use to switch models.".into()
            }
            Forget(i) => panel.confirm = Some(i),
            Confirm(i) if panel.confirm == Some(i) => {
                let cfg = panel.get(i)?.clone();
                panel.list = self.db.run(move |e| {
                    e.forget(cfg)?;
                    Connection::saved(&e.db)
                })?;
                panel.clear();
                self.active.status =
                    "Connection removed. Other models on the same endpoint keep their key.".into()
            }
            Confirm(_) => {}
        }
        Ok(())
    }
    fn catalog_panel(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        let c = &self.connections;
        let send = Input::Connection;
        let selected = &c.fields[Field::Model as usize];
        let mut panel = column![
            row![
                button(if c.looking_up() {
                    "Cancel"
                } else if c.protocol() == "openrouter" {
                    "Load public models"
                } else {
                    "Load local models"
                })
                .on_press(send(LoadCatalog)),
                text_input("Filter by name or model ID", &c.query)
                    .on_input(|v| Input::Connection(Filter(v)))
            ]
            .spacing(8),
            text(&c.directory.note).size(14)
        ]
        .spacing(6);
        let lower = c.query.trim().to_lowercase();
        let mut matches = c.directory.models.iter().filter(|m| m.matches(&lower));
        for model in matches.by_ref().take(6) {
            let mut line = row![
                text(format!(
                    "{}   {}\n{}",
                    model.id,
                    model.name,
                    model.describe()
                ))
                .size(14)
                .width(Fill),
                button("Select").on_press(send(Pick(model.id.clone())))
            ]
            .spacing(6);
            if &model.id == selected && model.prices.is_some() {
                line = line.push(button("Copy rates").on_press(send(CopyRates(model.id.clone()))));
            }
            panel = panel.push(line);
        }
        if matches.next().is_some() {
            panel = panel.push(text("Showing six results. Narrow the filter for more.").size(14));
        }
        panel.into()
    }
    fn router_panel(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        let c = &self.connections;
        let selected = &c.fields[Field::Model as usize];
        let mut panel = column![
            text(ENDPOINT).size(14),
            text_input("Organization/model ID", selected)
                .on_input(|v| Input::Connection(Set(Field::Model, v))),
            self.catalog_panel()
        ]
        .spacing(6);
        if c.capabilities.is_some_and(|v| !v.tools) {
            panel = panel.push(text(
                "No tools listed. Use plain text with actions off or choose a model with tools.",
            ));
        }
        panel=panel
            .push(text_input("Optional upstream provider slugs, in order",&c.upstreams).on_input(|v|Input::Connection(Upstreams(v))))
            .push(text("Blank lets OpenRouter choose per request. One slug restricts the provider. A comma-separated list allows fallback within that list. A base slug can cover several regions.").size(14))
            .push(text("Requires parameter support and requests providers that deny data collection. OpenRouter still receives the request.").size(14))
            .push(checkbox(c.zdr).label("Require zero data retention endpoints").on_toggle(|v|Input::Connection(Zdr(v))))
            .push(checkbox(c.video).label("Enable video_url input").on_toggle(|v|Input::Connection(Video(v))));
        panel.into()
    }
    pub(super) fn text_only(&self) -> bool {
        self.connections
            .list
            .iter()
            .find(|c| c.route == self.active.plan.route)
            .is_some_and(|c| c.generation.text_only)
    }
    pub(super) fn models(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        use Field::*;
        let v = &self.active;
        let c = &self.connections;
        let send = Input::Connection;
        let mut content=column![
            text("Model for the next turn").size(23),
            text(format!("{}   ·   {}   ·   {}",v.plan.route.provider,v.plan.route.model,v.plan.route.endpoint)).size(15),
            text("Conversation history follows the selected model. The current turn keeps its settings."),
        ].spacing(10);
        for (i, saved) in c.list.iter().enumerate() {
            let r = &saved.route;
            content = content.push(
                row![
                    text(format!(
                        "{} / {}    {} · {:?} · {}\n{}{}",
                        r.provider,
                        r.model,
                        r.protocol,
                        r.transport,
                        if saved.ordered { "speak()" } else { "text" },
                        r.endpoint,
                        saved
                            .generation
                            .router
                            .as_ref()
                            .map_or(String::new(), |g| format!(
                                "\nProviders · {}{}",
                                if g.providers.is_empty() {
                                    "Gateway selection".to_owned()
                                } else {
                                    g.providers.join(" → ")
                                },
                                if g.zdr { " · ZDR" } else { "" }
                            ))
                    ))
                    .size(14)
                    .width(Fill),
                    button("Use").on_press(send(Apply(i))),
                    button("Edit").on_press(send(Edit(i))),
                    if c.confirm == Some(i) {
                        button("Confirm removal").on_press(send(Confirm(i)))
                    } else {
                        button("Remove").on_press(send(Forget(i)))
                    }
                ]
                .spacing(8),
            );
        }
        let input = |f: Field, hint: &'static str| {
            text_input(hint, &c.fields[f as usize]).on_input(move |s| send(Set(f, s)))
        };
        let protocol = c.protocol();
        let mode =
            |p, label| button(label).on_press_maybe((protocol != p).then_some(send(Protocol(p))));
        let trans = |t, label| {
            button(label).on_press_maybe((c.transport != t).then_some(send(Transport(t))))
        };
        content = content
            .push(row![
                container(text("Connection").size(21))
                    .id("connection")
                    .width(Fill),
                button("Clear form").on_press(send(New))
            ])
            .push(
                row![
                    mode("chat", "Chat"),
                    mode("responses", "Responses"),
                    mode("anthropic", "Messages"),
                    mode("gemini", "Gemini"),
                    mode("openrouter", "OpenRouter"),
                    button("Ollama defaults").on_press(send(Ollama))
                ]
                .spacing(8)
                .wrap(),
            );
        if protocol == "openrouter" {
            content = content.push(self.router_panel());
        } else {
            content = content
                .push(
                    row![
                        input(Provider, "Provider ID"),
                        input(Model, "Exact model ID")
                    ]
                    .spacing(8),
                )
                .push(input(
                    Destination,
                    "Full HTTPS endpoint or numeric HTTP loopback URL",
                ));
            if c.local_catalog() {
                content=content.push(self.catalog_panel())
                    .push(text("Local only checks the address and explicit cloud tags. A local server or alias can forward requests elsewhere.").size(14));
            }
            if protocol == "chat" {
                let profile = |chat: ChatProfile, label: &'static str| {
                    button(text(label).size(14))
                        .on_press_maybe((c.chat != chat).then_some(send(Profile(chat))))
                };
                content = content
                    .push(text("Chat compatibility").size(16))
                    .push(row![
                        profile(ChatProfile::Standard,"Standard"),
                        profile(ChatProfile::Automatic,"Automatic tools"),
                        profile(ChatProfile::Glm,"GLM"),
                        profile(ChatProfile::DeepSeek,"DeepSeek"),
                        profile(ChatProfile::KimiPositional,"Kimi positional IDs")
                    ].spacing(6).wrap())
                    .push(text(match c.chat {
                        ChatProfile::Standard => "Ordered replies request a required tool choice.",
                        ChatProfile::Automatic => "Let the endpoint choose tools. Ordered replies still require speak() or action calls.",
                        ChatProfile::Glm => "Automatic choice and GLM tool streaming. Leave thinking at default if your model requires it.",
                        ChatProfile::DeepSeek => "Automatic choice works with DeepSeek thinking. Check media support before sending.",
                        ChatProfile::KimiPositional => "Automatic choice with name:index IDs for tool results in each assistant block."
                    }).size(14));
                if c.chat.thinking_control() {
                    let thinking = |value, label: &'static str| {
                        button(text(label).size(14))
                            .on_press_maybe((c.thinking != value).then_some(send(Thinking(value))))
                    };
                    content = content.push(
                        row![
                            text("Thinking"),
                            thinking(None, "Provider default"),
                            thinking(Some(true), "On"),
                            thinking(Some(false), "Off")
                        ]
                        .spacing(6),
                    );
                }
                content = content.push(
                    checkbox(c.single_system)
                        .label("Combine system messages at the start for strict Chat templates")
                        .on_toggle(|v| Input::Connection(SingleSystem(v))),
                );
            }
        }
        content=content.push(row![trans(h_call::prompt::Transport::Auto,if protocol=="responses"{"Auto · WebSocket first"}else{"Default HTTP"}),trans(h_call::prompt::Transport::HttpStream,"HTTP stream"),trans(h_call::prompt::Transport::HttpJson,"HTTP JSON")].spacing(8))
            .push(checkbox(c.plain).label("Plain text with deferred actions instead of ordered speak() calls").on_toggle(move|v|send(Plain(v))))
            .push(checkbox(c.text_only).label("Text only   ·   Send labels in place of images and videos, including history").on_toggle(move|v|send(TextOnly(v))))
            .push(text_input("API key   ·   blank keeps this destination’s key",c.key.as_str()).secure(true).on_input(move|s|send(Key(sound::Field(Secret::new(s))))))
            .push(text("HTTPS requires a key. A key belongs to this provider, protocol and exact URL. Changing any of those clears the field.").size(14))
            .push(row![container(text("Request timeout in seconds")).id("generation").width(240),input(Timeout,"90   ·   1–3600 per request")].align_y(iced_wgpu::core::Alignment::Center).spacing(8))
            .push(text("Optional generation settings   ·   empty fields use provider defaults").size(17))
            .push(row![input(Tokens,"Max tokens"),input(Temperature,"Temperature"),input(TopP,"Top P"),input(Effort,"Reasoning effort")].spacing(8));
        if Settings::supports_penalties(protocol, c.chat) {
            content = content.push(
                row![
                    input(Frequency, "Frequency penalty · −2 to 2"),
                    input(Presence, "Presence penalty · −2 to 2")
                ]
                .spacing(8),
            );
        }
        if protocol == "gemini" {
            content=content.push(text(if c.transport==h_call::prompt::Transport::HttpJson {
                "Use /models/MODEL:generateContent with your model ID and no query string."
            }else{
                "Use /models/MODEL:streamGenerateContent. The client adds the SSE query. Keep keys out of the URL."
            }).size(14)).push(text("Block from the selected risk level").size(17));
            for (i, (category, _)) in Threshold::CATEGORIES.iter().enumerate() {
                let mut options = row![text(*category).width(170)].spacing(6);
                for v in [
                    Threshold::Provider,
                    Threshold::Low,
                    Threshold::Medium,
                    Threshold::High,
                    Threshold::None,
                ] {
                    options = options.push(
                        button(text(format!("{v:?}")))
                            .on_press_maybe((c.safety[i] != v).then_some(send(Safety(i, v)))),
                    );
                }
                content = content.push(options)
            }
        }
        if protocol == "anthropic" {
            content=content.push(text("Messages requires Max tokens. Effort enables adaptive thinking on compatible models. Use the full /v1/messages URL.").size(14))
                .push(checkbox(c.cache).label("Request provider prompt caching for long calls. Cache writes may cost extra.").on_toggle(move|v|send(PromptCache(v))))
                .push(input(Budget,"Manual thinking budget · compatible older models only"))
                .push(text("Choose effort or a budget. Leave both empty for model defaults. Manual thinking requires at least 1024 tokens and less than Max tokens.").size(14))
                .push(checkbox(c.legacy).label("Legacy 2023-06-01 API for models with sampling controls").on_toggle(move|v| send(Legacy(v))));
            if c.legacy {
                content = content.push(input(
                    TopK,
                    "Top K · 0–500 without thinking on compatible models",
                ));
            }
        }
        if protocol == "chat" {
            content = content
                .push(
                    checkbox(c.usage)
                        .label("Request streamed usage")
                        .on_toggle(move |v| send(Usage(v))),
                )
                .push(
                    checkbox(c.modern)
                        .label("Use max_completion_tokens")
                        .on_toggle(move |v| send(Modern(v))),
                )
                .push(
                    checkbox(c.video)
                        .label("Supports video_url attachments")
                        .on_toggle(move |v| send(Video(v))),
                );
        }
        content = content
            .push(input(
                Reject,
                "Reject replies starting with…   ·   separate prefixes with |",
            ))
            .push(container(text("USD per million tokens   ·   optional").size(15)).id("pricing"))
            .push(
                row![
                    input(InputRate, "Input"),
                    input(OutputRate, "Output"),
                    input(CacheRead, "Cache read"),
                    input(CacheWrite, "Cache write")
                ]
                .spacing(8),
            )
            .push(button("Authorize and save connection").on_press(send(Save)))
            .push(text("Quick local connection").size(20))
            .push(text_input("Full loopback URL", &v.endpoint).on_input(Input::Endpoint))
            .push(text_input("Model ID", &v.model).on_input(Input::Model))
            .push(
                row![
                    button("Chat text").on_press(Input::Local),
                    button("Chat speak()").on_press(Input::Speak)
                ]
                .spacing(8),
            )
            .push(text("Responses   ·   speak()"))
            .push(
                row![
                    button("WebSocket").on_press(Input::Responses(h_call::prompt::Transport::Auto)),
                    button("HTTP stream")
                        .on_press(Input::Responses(h_call::prompt::Transport::HttpStream)),
                    button("HTTP JSON")
                        .on_press(Input::Responses(h_call::prompt::Transport::HttpJson))
                ]
                .spacing(8),
            );
        scrollable(content.padding(8))
            .id("settings-panel")
            .height(Fill)
            .into()
    }
}

#[test]
fn openrouter_catalog_is_explicit_anonymous_and_separate_from_authorization() -> Result<()> {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    use {Control::*, Field::*};
    let mut app = Scratch::new()?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = format!("http://{}/api/v1/models", listener.local_addr()?);
    app.db.run(move |h| {
        h.model_list_url = Some(endpoint.parse().unwrap());
        Ok(())
    })?;
    app.connection(Protocol("openrouter"))?;
    app.connection(Key(sound::Field(Secret::new("keep-private".into()))))?;
    app.connection(Set(Model, "fixture/unlisted".into()))?;
    app.connection(Upstreams("test/east, mirror".into()))?;
    app.connection(Zdr(true))?;
    assert!(!app.connections.looking_up());
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut headers = BufReader::new(stream.try_clone()?).lines();
        assert_eq!(headers.next().unwrap()?, "GET /api/v1/models HTTP/1.1");
        for line in headers {
            let line = line?.to_lowercase();
            if line.is_empty() {
                break;
            }
            assert!(
                !line.contains("authorization")
                    && !line.contains("keep-private")
                    && !line.contains("fixture/")
            );
        }
        let response=json!({"data":[
            {"id":"openrouter/auto"},{"id":"fixture/x:online"},{"id":"fixture/image","architecture":{"output_modalities":["image"]}},
            {"id":"fixture/text","name":"Short","pricing":{"prompt":"-1","completion":"0.000003"},"architecture":{"input_modalities":["text"]},"supported_parameters":[]},
            {"id":"fixture/r","name":"Relay\nExample","context_length":50000,
             "architecture":{"input_modalities":["text","image","video"],"output_modalities":["text"]},
             "supported_parameters":["tools"],"pricing":{"prompt":"0.000001","completion":"0.000004","input_cache_read":"0"}},
            {"id":"fixture/r"}
        ]}).to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
    });
    app.connection(LoadCatalog)?;
    let limit = Instant::now() + Duration::from_secs(4);
    while app.connections.looking_up() {
        assert!(Instant::now() < limit);
        app.poll()?;
        std::thread::sleep(Duration::from_millis(5));
    }
    server.join().unwrap()?;
    assert_eq!(app.connections.directory.models.len(), 2);
    assert_eq!(app.connections.form()?.route.model, "fixture/unlisted");
    let id = "fixture/r".to_string();
    assert!(app.connections.listed(&id)?.matches("relayexample"));
    assert!(app.connections.listed("fixture/text")?.prices.is_none());
    app.connection(Pick(id.clone()))?;
    assert!(app.connections.form()?.generation.prices.is_none());
    app.connection(CopyRates(id))?;
    app.connection(Save)?;
    assert!(app.connection(Apply(0)).is_err()); // Local-only preset never leaves the machine.
    app.connection(Edit(0))?;
    let cfg = app.connections.form()?;
    assert_eq!(cfg, app.connections.list[0]);
    let pp = cfg.generation.prices.unwrap();
    assert_eq!((pp.input, pp.output, pp.cache_read), (1., 4., Some(0.)));
    let policy = cfg.generation.router.unwrap();
    assert!(policy.zdr && policy.capabilities.unwrap().video);
    assert_eq!(policy.providers, ["test/east", "mirror"]);
    assert!(cfg.chat_video);
    assert!(
        app.connection(Set(Destination, "https://example.invalid/".into()))
            .is_err()
    );
    app.connection(Pick("fixture/text".into()))?;
    let text = app.connections.form()?;
    assert!(text.generation.prices.is_none());
    assert!(!text.chat_video);
    assert!(!text.generation.router.unwrap().capabilities.unwrap().tools);
    app.connection(Protocol("chat"))?;
    assert!(app.connections.form().is_err());
    Ok(())
}

#[test]
fn local_catalog_never_sends_the_form_key_or_mistakes_cloud_inference_for_local() -> Result<()> {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    use {Control::*, Field::*};
    for invalid in [
        "https://openai.invalid/v1/chat/completions",
        "http://127.0.0.1.evil.invalid/v1/chat/completions",
        "http://user@127.0.0.1/v1/chat/completions",
        "http://127.0.0.1/v1/chat/completions?key=redacted",
        "http://localhost/v1/responses",
        "http://127.0.0.1/elsewhere",
    ] {
        assert!(local_url(invalid).is_none(), "{invalid}");
    }
    assert_eq!(
        local_url("http://[::1]:11434/v1/responses")
            .unwrap()
            .as_str(),
        "http://[::1]:11434/v1/models"
    );
    let mut app = Scratch::new()?;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    app.connection(Ollama)?;
    assert!(app.connections.local_catalog());
    let endpoint = format!("http://{}/v1/chat/completions", server.local_addr()?);
    app.connection(Set(Destination, endpoint.clone()))?;
    app.connection(Set(Model, "not-yet-picked".into()))?;
    app.connection(Key(sound::Field(Secret::new("fixture-key".into()))))?;
    assert!(!app.connections.looking_up());
    let worker = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut c, _) = server.accept()?;
        c.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut headers = BufReader::new(c.try_clone()?).lines();
        assert_eq!(headers.next().unwrap()?, "GET /v1/models HTTP/1.1");
        for line in headers {
            let line = line?.to_lowercase();
            if line.is_empty() {
                break;
            }
            assert!(
                !line.contains("authorization")
                    && !line.contains("fixture-key")
                    && !line.contains("not-yet-picked")
            );
        }
        let response=serde_json::json!({"data":[{"id":"speech:8b"},{"id":"remote:cloud"},{"id":"speech:8b"},{"id":"line\nbreak"},{"id":7}]}).to_string();
        write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
    });
    app.connection(LoadCatalog)?;
    let limit = Instant::now() + Duration::from_secs(4);
    while app.connections.looking_up() {
        app.poll()?;
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.join().unwrap()?;
    assert_eq!(app.connections.directory.models.len(), 2);
    assert_eq!(app.connections.form()?.route.model, "not-yet-picked");
    app.connection(Pick("remote:cloud".into()))?;
    assert!(app.connections.form()?.route.check(true).is_err());
    app.connection(Pick("speech:8b".into()))?;
    assert_eq!(app.active.plan.route.provider, "script");
    app.connection(Save)?;
    app.connection(Apply(0))?;
    app.connection(Edit(0))?;
    let cfg = app.connections.form()?;
    assert_eq!(cfg.route.model, "speech:8b");
    assert_eq!(cfg.route.endpoint.as_str(), endpoint);
    assert!(cfg.generation.single_system);
    app.connection(Set(
        Destination,
        "https://example.invalid/v1/chat/completions".into(),
    ))?;
    assert!(app.connection(LoadCatalog).is_err());
    assert!(app.connection(Pick("speech:8b".into())).is_err());
    Ok(())
}
