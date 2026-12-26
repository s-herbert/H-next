//! Authorize a model separately from applying it to the next turn.
use super::*;
use crate::provider::catalog::{Directory, Lookup, local_url};
use crate::{provider::Connection, secrets::Secret};
use h_call::generation::{
    ChatProfile, Prices, Settings, Threshold,
    router::{Capabilities, ENDPOINT, Routing},
};
mod services;
#[cfg(test)]
mod tests;
mod view;
pub use services::Service;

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
    Choose(Service),
    SelectModel(String),
    Advanced,
    Manual,
    ManageKey,
    Use,
    Saved,
    SingleSystem(bool),
    Profile(ChatProfile),
    Thinking(Option<bool>),
    Filter(String),
    CatalogPage(usize),
    Browse,
    ReviewHosting(Id),
    AllowHosting(Id),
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
    service: Option<Service>,
    advanced: bool,
    manual: bool,
    manage_key: bool,
    saved: bool,
    // Only public destination details. Never put a credential in a selection.
    recent: std::collections::HashMap<String, Route>,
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
    catalog_page: usize,
    browsing: bool,
    hosting: Option<Id>,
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
    fn reset_form(&mut self) {
        *self = Panel {
            list: std::mem::take(&mut self.list),
            recent: std::mem::take(&mut self.recent),
            ..Default::default()
        };
    }
    fn remember(&mut self, index: usize) -> Result<()> {
        let route = self.get(index)?.route.clone();
        self.recent.insert(route.provider.clone(), route);
        Ok(())
    }
    pub(super) fn start(&mut self, route: &Route) {
        self.reset_form();
        if let Some(index) = self.list.iter().position(|v| v.route == *route) {
            // The index was found in this list. Loading never applies a route.
            let _ = self.edit(index);
            let _ = self.remember(index);
        }
    }
    pub(super) fn reveal(&mut self, section: &str) {
        self.saved = section == "saved";
        self.manage_key = section == "connection";
        self.advanced = matches!(section, "generation" | "pricing" | "advanced");
    }
    pub(super) fn wide(&self) -> bool {
        self.advanced || self.saved || self.service == Some(Service::Custom)
    }
    pub(super) fn short_label(route: &Route) -> String {
        if matches!(route.provider.as_str(), "loopback" | "loopback-speak") {
            return format!("Local  ·  {}", route.model);
        }
        let service = Service::recognize(route);
        match service {
            Service::Custom => format!(
                "{}  ·  {}  ·  {}",
                route.provider,
                route.model,
                route.endpoint.host_str().unwrap_or("")
            ),
            Service::OpenRouter | Service::Ollama | Service::Studio => format!(
                "{}  ·  {}",
                service.spec().label.split("  ").next().unwrap_or(""),
                route.model
            ),
            _ => service.name(&route.model).to_owned(),
        }
    }
    fn sync_gemini(&mut self) {
        if self.service != Some(Service::Gemini) {
            return;
        }
        let endpoint =
            Service::Gemini.endpoint(&self.fields[Field::Model as usize], self.transport);
        if endpoint != self.fields[Field::Destination as usize] {
            self.key = Secret::default();
            self.fields[Field::Destination as usize] = endpoint;
        }
    }
    fn prepare(&mut self, service: Service, model: &str) {
        use Field::*;
        self.reset_form();
        let spec = service.spec();
        self.service = Some(service);
        self.protocol = spec.protocol;
        self.fields[Provider as usize] = spec.id.into();
        self.fields[Model as usize] = model.into();
        self.fields[Destination as usize] = service.endpoint(model, self.transport);
        self.single_system = service == Service::Ollama;
        self.chat = match service {
            Service::Glm => ChatProfile::Glm,
            Service::Kimi => ChatProfile::KimiPositional,
            Service::DeepSeek => ChatProfile::DeepSeek,
            Service::Ollama | Service::Studio => ChatProfile::Automatic,
            _ => ChatProfile::Standard,
        };
        if service == Service::Claude {
            self.fields[Tokens as usize] = "8192".into();
            self.legacy = model.contains("-4-5");
        }
        if service == Service::Grok {
            self.fields[Timeout as usize] = "360".into();
        }
    }
    fn choose(&mut self, service: Service) -> Result<()> {
        if self.service == Some(service) {
            return Ok(());
        }
        let recent = self.recent.get(service.spec().id);
        let previous = self
            .list
            .iter()
            .rposition(|c| Service::recognize(&c.route) == service && Some(&c.route) == recent)
            .or_else(|| {
                self.list
                    .iter()
                    .rposition(|c| Service::recognize(&c.route) == service)
            });
        if service != Service::Custom
            && let Some(i) = previous
        {
            self.reset_form();
            self.edit(i)?;
        } else {
            self.prepare(service, "");
        }
        Ok(())
    }
    fn select_model(&mut self, model: &str) -> Result<()> {
        let service = self
            .service
            .ok_or(Error::Invalid("Choose a provider first"))?;
        let spec = service.spec();
        let saved = self
            .list
            .iter()
            .rposition(|c| c.route.model == model && Service::recognize(&c.route) == service);
        if service == Service::Custom
            || (saved.is_none() && !spec.models.iter().any(|&(id, _)| id == model))
        {
            return Err(Error::Invalid("Choose a model from this provider"));
        }
        if model == self.fields[Field::Model as usize] {
            // Re-selecting the current row should not erase pending edits.
            return Ok(());
        }
        // Selection never inherits another model's tuning, terms or prices.
        // Gemini encodes its model in its URL, so even changing models there
        // invalidates an unsubmitted key. Reuse only on an exact destination.
        let address = self.fields[Field::Destination as usize].clone();
        let key = std::mem::take(&mut self.key);
        let directory = std::mem::take(&mut self.directory);
        let advanced = self.advanced;
        if let Some(index) = saved {
            self.edit(index)?;
        } else {
            self.prepare(service, model);
        }
        self.directory = directory;
        self.advanced = advanced;
        if self.fields[Field::Destination as usize] == address {
            self.key = key;
        }
        Ok(())
    }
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
            self.browsing = !dir.models.is_empty();
            self.catalog_page = 0;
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
        if self.service != Some(Service::Custom)
            && self
                .list
                .iter()
                .any(|c| c.route.model == id && Some(Service::recognize(&c.route)) == self.service)
        {
            // Revisit the saved settings, including routing limits. A
            // catalog refresh is never permission to enable video.
            self.select_model(id)?;
            self.capabilities = cap;
            self.video &= cap.is_none_or(|v| v.video);
            self.browsing = false;
            return Ok(());
        }
        if self.fields[Field::Model as usize] != id {
            self.rates(None);
        }
        self.fields[Field::Model as usize] = id.to_owned();
        self.capabilities = cap;
        self.video = cap.is_some_and(|c| c.video);
        self.browsing = false;
        self.query.clear();
        self.catalog_page = 0;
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
        self.manage_key = false;
        self.hosting = None;
        self.browsing = false;
        self.catalog_page = 0;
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
        // An OpenRouter directory can survive closing its form, but it
        // must never appear as the model list for another destination.
        if c.route.protocol != self.protocol() {
            self.directory = Directory::default();
        }
        self.clear();
        self.service = Some(Service::recognize(&c.route));
        self.manual = false;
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
        if !matches!(action, ReviewHosting(_) | AllowHosting(_) | Key(_)) {
            panel.hosting = None;
        }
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
                if matches!(f, Field::Model) {
                    panel.sync_gemini();
                } else if matches!(f, Field::Destination | Field::Provider) {
                    panel.service = Some(Service::Custom);
                }
            }
            Key(key) => panel.key = key.0,
            Protocol(p) => {
                panel.clear();
                panel.service = Some(Service::Custom);
                if panel.protocol() != p && (p == "openrouter" || panel.protocol() == "openrouter")
                {
                    panel.reset_form();
                    if p == "openrouter" {
                        panel.service = Some(Service::OpenRouter);
                        panel.fields[Field::Provider as usize] = p.into();
                        panel.fields[Field::Destination as usize] = ENDPOINT.into();
                    }
                }
                if p != "openrouter" {
                    panel.service = Some(Service::Custom);
                }
                panel.protocol = p;
            }
            Choose(service) => {
                panel.choose(service)?;
                self.active.status.clear();
            }
            SelectModel(id) => {
                panel.select_model(&id)?;
                self.active.status.clear();
            }
            Advanced => panel.advanced = !panel.advanced,
            Manual => panel.manual = !panel.manual,
            ManageKey => {
                panel.manage_key = !panel.manage_key;
                if !panel.manage_key {
                    panel.key = Secret::default();
                }
            }
            Saved => panel.saved = !panel.saved,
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
                    panel.query.clear();
                    panel.browsing = false;
                }
            }
            Filter(v) => {
                panel.query = v;
                panel.catalog_page = 0;
            }
            CatalogPage(page) => panel.catalog_page = page,
            Browse => {
                panel.browsing = !panel.browsing;
                panel.query.clear();
                panel.catalog_page = 0;
            }
            ReviewHosting(id) if panel.hosting == Some(id) => panel.hosting = None,
            ReviewHosting(id) | AllowHosting(id) => {
                // A privacy change is its own explicit preset revision.
                // Do not publish an unrelated prompt draft along with it.
                let confirm = matches!(action, AllowHosting(_));
                if !self.active.setup
                    || self.active.prompts.tab != prompts::Tab::Model
                    || id != self.active.plan.revision
                    || (confirm && panel.hosting != Some(id))
                {
                    return Err(Error::Invalid("Review the current preset first"));
                }
                panel.hosting = None;
                let mut doc = self.db.run(move |h| h.db.inspect(id))?;
                if !doc.local_only || self.active.browsing.is_some() || self.active.doc() != doc {
                    self.active.status =
                        "Review and save the preset draft before changing model access.".into();
                    return self.open_page(settings::Page::Setup(prompts::Tab::Presets));
                }
                let route = panel.form()?.route;
                route.check(false)?;
                if route.check(true).is_ok() {
                    return Err(Error::Invalid("This model can already use local prompts"));
                }
                doc.local_only = false;
                if doc.for_route(&route).is_err() {
                    return Err(Error::Invalid(
                        "An enabled prompt still requires a local model. Review its rules first.",
                    ));
                }
                if !confirm {
                    panel.hosting = Some(id);
                    return Ok(());
                }
                self.prompt(prompts::Control::Toggle(prompts::Flag::StackLocal, false))?;
                self.save_preset()?;
                self.active.status = "Preset saved. Choose Use model when ready.".into();
            }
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
            Transport(t) => {
                panel.transport = t;
                panel.sync_gemini();
            }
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
            New => panel.reset_form(),
            Edit(i) => panel.edit(i)?,
            Apply(i) => {
                let mut plan = self.active.plan.clone();
                let saved = panel.get(i)?.clone();
                plan.route = saved.route.clone();
                self.db.run(move |h| h.check_model_access(&saved))?;
                self.db.bind(self.active.call, &plan)?;
                self.active.plan = plan;
                panel.edit(i)?;
                panel.remember(i)?;
                if self.active.setup && self.active.prompts.tab == prompts::Tab::Model {
                    self.active.status.clear();
                } else {
                    self.active.status = "Applied for next turn".into();
                }
                self.active.preview = Default::default();
                panel.clear();
                self.refresh_fallback()?;
            }
            Save | Use => {
                let conn = panel.form()?;
                let activate = matches!(action, Use);
                if activate
                    && panel.key.is_empty()
                    && let Some(saved) = panel.list.iter().position(|c| *c == conn)
                {
                    return self.connection(Apply(saved));
                }
                let exact = conn.route.clone();
                // Check the applied revision, including instruction variants,
                // before saving a key or changing the in-use model.
                if activate {
                    let revision = self.active.plan.revision;
                    let route = exact.clone();
                    self.db
                        .run(move |h| h.db.inspect(revision)?.for_route(&route).map(|_| ()))?;
                }

                // A validation error leaves the key in this secure field.
                // Changing destination, closing or success clears it.
                let key = panel.key.clone();
                panel.list = self.db.run(move |e| {
                    e.configure(conn, key)?;
                    Connection::saved(&e.db)
                })?;
                panel.clear();
                self.active.status = "Model saved".into();
                if activate {
                    let index = panel
                        .list
                        .iter()
                        .position(|v| v.route == exact)
                        .ok_or(Error::Invalid("Saved model unavailable"))?;
                    return self.connection(Apply(index));
                }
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
    pub(super) fn text_only(&self) -> bool {
        self.connections
            .list
            .iter()
            .find(|c| c.route == self.active.plan.route)
            .is_some_and(|c| c.generation.text_only)
    }
}
