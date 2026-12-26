//! Optional tuning, custom destinations and saved configurations.
use super::*;
use iced_widget::column;

fn transport_label(protocol: &str, transport: Method) -> &'static str {
    match transport {
        Method::Auto if protocol == "responses" => "Auto · WebSocket first",
        Method::Auto => "Default HTTP",
        Method::HttpStream => "HTTP stream",
        Method::HttpJson => "HTTP JSON",
    }
}

impl Panel {
    pub(super) fn router_panel(&self) -> View<'_> {
        use Control::*;
        column![
            heading("OpenRouter routing"),
            self.capabilities.is_some_and(|v| !v.tools).then(|| text(
                "No tools listed. Use plain text with all actions off or choose a model with tools."
            ).size(14).color(look::WARN)),
            column![
                hint("Upstream providers"),
                text_input("Provider slugs, separated by commas", &self.upstreams)
                    .on_input(|v| Change(Upstreams(v)))
            ].spacing(4),
            hint("Leave blank to let OpenRouter choose. One slug restricts routing. A list permits fallback in that order. A base slug can cover multiple regions."),
            hint("OpenRouter receives the request. H-next asks for parameter support and providers that deny data collection."),
            checkbox(self.zdr).label("Require endpoints with zero data retention").on_toggle(|v| Change(Zdr(v))),
            checkbox(self.video).label("Allow video_url attachments").on_toggle(|v| Change(Video(v)))
        ].spacing(10).into()
    }

    pub(super) fn destination(&self) -> View<'_> {
        use Control::*;
        use Field::*;
        let protocol = self.protocol();
        let mode = |p, label| choice(label, protocol == p, Protocol(p));
        let mut form = column![
            row![
                heading("Connection").width(Fill),
                button("Clear form").on_press(Change(New))
            ]
            .align_y(Center)
            .spacing(8),
            row![
                mode("chat", "Chat Completions"),
                mode("responses", "Responses"),
                mode("anthropic", "Anthropic Messages"),
                mode("gemini", "Gemini")
            ]
            .spacing(6)
            .wrap()
        ]
        .spacing(8);
        form = form
            .push(
                row![
                    self.field(Provider, "Provider ID", "A short name"),
                    self.field(Model, "Exact model ID", "As listed by the provider")
                ]
                .spacing(12),
            )
            .push(self.field(
                Destination,
                "Endpoint URL",
                "Full HTTPS URL or numeric HTTP loopback address",
            ));
        if protocol == "gemini" {
            form = form.push(hint(if self.transport == Method::HttpJson {
                    "Use /models/MODEL:generateContent with your model ID and no query string."
                } else {
                    "Use /models/MODEL:streamGenerateContent. H-next adds the streaming query. Keep keys out of the URL."
                }));
        } else if protocol == "anthropic" {
            form = form.push(hint(
                "Use the full /v1/messages URL and set Max tokens under Generation.",
            ));
        }
        if self.local_catalog() {
            form = form.push(self.catalog_panel())
                    .push(hint("Local checks cover the address and explicit cloud tags. A local server or alias can still forward requests elsewhere."));
        }
        section(form).padding(12).into()
    }

    pub(super) fn delivery(&self) -> View<'_> {
        use Control::*;
        let protocol = self.protocol();
        let method = |t| {
            choice(
                transport_label(protocol, t),
                self.transport == t,
                Transport(t),
            )
        };
        let mut options = column![
            heading("Transport and replies"),
            row![
                method(Method::Auto),
                method(Method::HttpStream),
                method(Method::HttpJson)
            ]
            .spacing(6)
            .wrap(),
            checkbox(self.plain)
                .label("Plain text with deferred actions")
                .on_toggle(|v| Change(Plain(v))),
            hint("By default the model interleaves speech and actions with speak() calls."),
            checkbox(self.text_only)
                .label("Text only   ·   Send labels for images and videos, including history")
                .on_toggle(|v| Change(TextOnly(v)))
        ]
        .spacing(10);
        if protocol == "chat" {
            let profile = |p, label| choice(label, self.chat == p, Profile(p));
            options = options
                .push(heading("Chat compatibility"))
                .push(row![
                    profile(ChatProfile::Standard, "Standard"),
                    profile(ChatProfile::Automatic, "Automatic tools"),
                    profile(ChatProfile::Glm, "GLM"),
                    profile(ChatProfile::DeepSeek, "DeepSeek"),
                    profile(ChatProfile::KimiPositional, "Kimi positional IDs")
                ].spacing(6).wrap())
                .push(hint(match self.chat {
                    ChatProfile::Standard => "Ordered replies require the model to choose a tool.",
                    ChatProfile::Automatic => "Let the endpoint choose tools. Ordered replies still require speak() or action calls.",
                    ChatProfile::Glm => "Automatic choice and GLM tool streaming. Keep default thinking if your model requires it.",
                    ChatProfile::DeepSeek => "Automatic choice supports DeepSeek thinking. Check media support before sending.",
                    ChatProfile::KimiPositional => "Automatic choice with name:index IDs for tool results in each assistant block."
                }));
            options = options.push(
                checkbox(self.single_system)
                    .label("Combine system messages at the start for strict templates")
                    .on_toggle(|v| Change(SingleSystem(v))),
            );
        }
        section(options).into()
    }

    pub(super) fn generation(&self) -> View<'_> {
        use Control::*;
        use Field::*;
        let protocol = self.protocol();
        let mut options = column![
            heading("Generation and limits"),
            hint("Leave optional fields blank to use the provider’s defaults."),
            row![
                self.field(Timeout, "Timeout in seconds", "90   ·   1–3600"),
                self.field(
                    Tokens,
                    "Max tokens",
                    if protocol == "anthropic" {
                        "Required"
                    } else {
                        "Default"
                    }
                ),
                self.field(Effort, "Reasoning effort", "Default")
            ]
            .spacing(12),
            row![
                self.field(Temperature, "Temperature", "Default"),
                self.field(TopP, "Top P", "Default")
            ]
            .spacing(12)
        ]
        .spacing(12);
        if Settings::supports_penalties(protocol, self.chat) {
            options = options.push(
                row![
                    self.field(Frequency, "Frequency penalty", "−2 to 2"),
                    self.field(Presence, "Presence penalty", "−2 to 2")
                ]
                .spacing(12),
            );
        }
        match protocol {
            "gemini" => {
                options = options.push(heading("Content filters")).push(hint(
                    "Block from the selected risk level. Default uses the provider’s settings.",
                ));
                for (i, (category, _)) in Threshold::CATEGORIES.iter().enumerate() {
                    let mut levels = row![text(*category).width(155)].align_y(Center).spacing(6);
                    for (level, name) in [
                        (Threshold::Provider, "Default"),
                        (Threshold::Low, "Low"),
                        (Threshold::Medium, "Medium"),
                        (Threshold::High, "High"),
                        (Threshold::None, "None"),
                    ] {
                        levels =
                            levels.push(choice(name, self.safety[i] == level, Safety(i, level)));
                    }
                    options = options.push(levels.wrap());
                }
            }
            "anthropic" => {
                options = options
                    .push(self.field(Budget, "Manual thinking budget", "Compatible older models only"))
                    .push(hint("Choose adaptive effort or a manual budget. Use at least 1,024 tokens and less than Max tokens for a budget. Leave both blank for model defaults."))
                    .push(checkbox(self.cache).label("Request prompt caching for long conversations").on_toggle(|v| Change(PromptCache(v))))
                    .push(hint("Cache writes may cost extra."))
                    .push(checkbox(self.legacy).label("Legacy 2023-06-01 API for models with sampling controls").on_toggle(|v| Change(Legacy(v))));
                if self.legacy {
                    options = options.push(self.field(
                        TopK,
                        "Top K",
                        "0–500 without thinking on compatible models",
                    ));
                } else {
                    options = options.push(hint("Temperature and Top P require the legacy API."));
                }
            }
            "chat" => {
                options = options
                    .push(
                        checkbox(self.usage)
                            .label("Request streamed usage")
                            .on_toggle(|v| Change(Usage(v))),
                    )
                    .push(
                        checkbox(self.modern)
                            .label("Use max_completion_tokens")
                            .on_toggle(|v| Change(Modern(v))),
                    )
                    .push(
                        checkbox(self.video)
                            .label("Allow video_url attachments")
                            .on_toggle(|v| Change(Video(v))),
                    );
            }
            _ => {}
        }
        options = options.push(self.field(
            Reject,
            "Reject replies starting with",
            "Separate prefixes with |",
        ));
        section(options).id("generation").into()
    }

    pub(super) fn prices(&self) -> View<'_> {
        use Field::*;
        section(
            column![
                heading("Token prices"),
                hint("Optional USD per million tokens. Set input and output prices together."),
                row![
                    self.field(InputRate, "Input", "USD"),
                    self.field(OutputRate, "Output", "USD"),
                    self.field(CacheRead, "Cache read", "USD"),
                    self.field(CacheWrite, "Cache write", "USD")
                ]
                .spacing(12)
            ]
            .spacing(10),
        )
        .id("pricing")
        .into()
    }
}

impl Scratch {
    pub(super) fn saved_models(&self) -> View<'_> {
        use Control::*;
        let c = &self.connections;
        let active = &self.active.plan.route;
        let mut content = column![].spacing(12);
        if c.list.is_empty() {
            content = content.push(hint("No saved models yet."));
        }
        for (i, entry) in c.list.iter().enumerate() {
            let r = &entry.route;
            let selected = active == r;
            let mut details = column![
                text(Panel::short_label(r))
                    .color(if selected { look::ACCENT } else { look::INK })
                    .wrapping(Wrapping::WordOrGlyph),
                (c.advanced || Service::recognize(r) == Service::Custom).then(|| column![
                    text(format!(
                        "{}   ·   {}   ·   {}",
                        r.protocol,
                        transport_label(&r.protocol, r.transport),
                        if entry.ordered {
                            "speak()"
                        } else {
                            "Plain text"
                        }
                    ))
                    .size(13)
                    .color(look::MUTED),
                    hint(r.endpoint.as_str()).wrapping(Wrapping::WordOrGlyph)
                ]
                .spacing(3))
            ]
            .spacing(3)
            .width(Fill);
            if let Some(gateway) = &entry.generation.router {
                let providers = if gateway.providers.is_empty() {
                    "Gateway selection".to_owned()
                } else {
                    gateway.providers.join(" → ")
                };
                let policy = if gateway.zdr {
                    "   ·   Zero data retention"
                } else {
                    ""
                };
                details = details.push(
                    text(format!("{providers}{policy}"))
                        .size(13)
                        .color(look::MUTED),
                );
            }
            content = content.push(
                row![
                    details,
                    choice(if selected { "In use" } else { "Use" }, selected, Apply(i)),
                    button("Edit").on_press(Change(Edit(i))),
                    if c.confirm == Some(i) {
                        button("Confirm removal")
                            .style(look::danger)
                            .on_press(Change(Confirm(i)))
                    } else {
                        button("Remove")
                            .style(look::danger)
                            .on_press(Change(Forget(i)))
                    }
                ]
                .align_y(Center)
                .spacing(8),
            );
        }
        content.into()
    }

    pub(super) fn local_model_form(&self) -> View<'_> {
        let v = &self.active;
        section(column![
            heading("Quick local connection"),
            hint("These shortcuts apply a loopback model to the next turn without saving a profile connection."),
            column![hint("Loopback URL"), text_input("Full local HTTP endpoint", &v.endpoint).on_input(Input::Endpoint)].spacing(4),
            column![hint("Model ID"), text_input("Local model ID", &v.model).on_input(Input::Model)].spacing(4),
            row![
                text("Chat").width(144),
                button("Plain text").on_press(Input::Local),
                button("speak()").on_press(Input::Speak)
            ].spacing(8).align_y(Center).wrap(),
            row![
                text("Responses · speak()").width(144),
                button("WebSocket").on_press(Input::Responses(Method::Auto)),
                button("HTTP stream").on_press(Input::Responses(Method::HttpStream)),
                button("HTTP JSON").on_press(Input::Responses(Method::HttpJson))
            ].spacing(8).align_y(Center).wrap()
        ].spacing(10)).into()
    }
}
