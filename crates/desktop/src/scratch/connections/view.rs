//! Saved routes and the pending form have different scopes. Only Use
//! changes the conversation binding. Catalog lookups remain explicit.
use super::*;
use Input::Connection as Change;
use h_call::prompt::Transport as Method;
use iced_wgpu::core::{Alignment::Center, text::Wrapping};
use iced_widget::{checkbox, column, pick_list};
use look::{ACCENT, Icon, MUTED, STRONG, glyph};
use look::{button, heading, hint, section, text_input};
use services::SERVICES;

type View<'a> = Element<'a, Input, Theme, Renderer>;

fn choice(label: &'static str, selected: bool, change: Control) -> View<'static> {
    let item = button(text(label).size(14)).padding([6, 10]);
    if selected {
        item.style(look::selected).into()
    } else {
        item.on_press(Change(change)).into()
    }
}

mod advanced;
mod catalog;

impl Panel {
    // Keep field names visible when the form is populated or autofilled.
    fn field(&self, f: Field, label: &'static str, placeholder: &str) -> View<'static> {
        column![
            hint(label),
            text_input(placeholder, &self.fields[f as usize])
                .on_input(move |s| Change(Control::Set(f, s)))
        ]
        .width(Fill)
        .spacing(4)
        .into()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ModelChoice {
    id: String,
    label: String,
}
impl std::fmt::Display for ModelChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn disclosure(label: &'static str, open: bool, msg: Control) -> View<'static> {
    button(
        row![
            glyph(if open { Icon::Down } else { Icon::Right }, 15., ACCENT),
            text(label).size(15).font(STRONG)
        ]
        .align_y(Center)
        .spacing(8),
    )
    .style(look::ghost)
    .padding([7, 0])
    .on_press(Change(msg))
    .into()
}

impl Panel {
    fn providers(&self) -> View<'_> {
        let Some(active) = self.service else {
            let mut list = column![heading("Choose a provider")].spacing(4);
            for &service in SERVICES {
                let label = service.spec().label;
                let (name, note) = label.split_once("  ·  ").unwrap_or((label, ""));
                list = list.push(
                    button(
                        row![
                            text(name).size(16).width(Fill).font(STRONG),
                            hint(note),
                            glyph(Icon::Right, 15., MUTED),
                        ]
                        .align_y(Center)
                        .spacing(14),
                    )
                    .width(Fill)
                    .style(look::ghost)
                    .padding([8, 5])
                    .on_press(Change(Control::Choose(service))),
                );
            }
            return list.into();
        };
        column![
            hint("Provider"),
            pick_list(SERVICES, Some(active), |s| Change(Control::Choose(s)))
                .padding([10, 13])
                .width(Fill)
                .style(look::select)
        ]
        .spacing(5)
        .into()
    }

    fn model_choices(&self, service: Service) -> View<'_> {
        let current = &self.fields[Field::Model as usize];
        let mut choices = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for id in self
            .list
            .iter()
            .rev()
            .filter(|c| Service::recognize(&c.route) == service)
            .map(|c| c.route.model.as_str())
            .chain(service.spec().models.iter().map(|&(id, _)| id))
        {
            if seen.insert(id) {
                choices.push(ModelChoice {
                    id: id.into(),
                    label: look::short(service.name(id), 53),
                });
            }
        }
        let mut body = column![].spacing(7);
        if !choices.is_empty() || !current.is_empty() {
            let selected = (!current.is_empty()).then(|| ModelChoice {
                label: look::short(service.name(current), 53),
                id: current.clone(),
            });
            let picker: View = if choices.is_empty() {
                text(current)
                    .color(ACCENT)
                    .wrapping(Wrapping::WordOrGlyph)
                    .into()
            } else {
                pick_list(choices, selected, |v| Change(Control::SelectModel(v.id)))
                    .placeholder("Choose a model")
                    .width(Fill)
                    .padding([10, 13])
                    .style(look::select)
                    .into()
            };
            body = body.push(hint("Model")).push(picker);
        }
        if matches!(
            service,
            Service::Ollama | Service::Studio | Service::OpenRouter
        ) {
            body = body.push(self.catalog_panel());
            if self.capabilities.is_some_and(|v| !v.tools) {
                body=body.push(text("This model has no listed tool support. Choose another for live speech and actions.").size(13).color(look::WARN));
            }
        }
        body.into()
    }

    fn thinking(&self, service: Service) -> Option<View<'_>> {
        let model = &self.fields[Field::Model as usize];
        if model.is_empty() {
            return None;
        }
        if self.chat.thinking_control() {
            if self.chat == ChatProfile::Glm
                && matches!(model.as_str(), "glm-5.3" | "glm-5.3-flash" | "glm-5.4")
            {
                return Some(hint("Thinking is always on for this model.").into());
            }
            return Some(
                row![
                    hint("Thinking").width(Fill),
                    choice("Auto", self.thinking.is_none(), Control::Thinking(None)),
                    choice(
                        "On",
                        self.thinking == Some(true),
                        Control::Thinking(Some(true))
                    ),
                    choice(
                        "Off",
                        self.thinking == Some(false),
                        Control::Thinking(Some(false))
                    )
                ]
                .align_y(Center)
                .spacing(6)
                .into(),
            );
        }
        let options = service.effort(model);
        if options.is_empty() || !self.fields[Field::Budget as usize].is_empty() {
            return None;
        }
        let effort = &self.fields[Field::Effort as usize];
        let mut items = vec![ModelChoice {
            id: String::new(),
            label: "Default".into(),
        }];
        items.extend(options.iter().map(|&level| {
            ModelChoice {
                id: level.into(),
                label: match level {
                    "minimal" => "Minimal",
                    "low" => "Low",
                    "medium" => "Medium",
                    "high" => "High",
                    "xhigh" => "Extra high",
                    "max" => "Maximum",
                    _ => level,
                }
                .into(),
            }
        }));
        let selected = items.iter().find(|v| v.id == *effort).cloned();
        Some(
            row![
                hint("Thinking").width(Fill),
                pick_list(items, selected, |choice| Change(Control::Set(
                    Field::Effort,
                    choice.id
                )))
                .placeholder("Custom")
                .padding([7, 12])
                .text_size(14)
                .width(166)
                .style(look::select)
            ]
            .align_y(Center)
            .spacing(8)
            .into(),
        )
    }

    fn credentials(&self, service: Service) -> Option<View<'_>> {
        let id = &self.fields[Field::Model as usize];
        let local = matches!(service, Service::Ollama | Service::Studio);
        if (local && !self.advanced && !self.manage_key && self.key.is_empty())
            || (service == Service::Gemini && id.is_empty())
        {
            return None;
        }
        let same = self.list.iter().any(|c| {
            c.route.provider == self.fields[Field::Provider as usize]
                && c.route.protocol == self.protocol()
                && c.route.endpoint.as_str() == self.fields[Field::Destination as usize]
        });
        let can_collapse = same && service != Service::Custom && !self.advanced;
        if can_collapse && !self.manage_key && self.key.is_empty() {
            return Some(disclosure("API key", false, Control::ManageKey));
        }
        let message = if same {
            "Leave blank to use an existing key"
        } else {
            "Paste API key"
        };
        let help = match service {
            Service::OpenAI => {
                "Use an OpenAI API key. API usage is billed separately from ChatGPT."
            }
            Service::Gemini => "Each Gemini model uses its own saved key entry.",
            Service::Ollama | Service::Studio => {
                "Only needed if you enabled authentication on the local server."
            }
            Service::Custom => "Hosted models require a key. Check the destination before saving.",
            _ => "Your provider may charge for replies.",
        };
        Some(
            column![
                if can_collapse && self.manage_key {
                    disclosure("API key", true, Control::ManageKey)
                } else {
                    hint(if local {
                        "Local API key (optional)"
                    } else {
                        "API key"
                    })
                    .into()
                },
                text_input(message, self.key.as_str())
                    .id("model-key")
                    .secure(true)
                    .on_input(|s| Change(Control::Key(sound::Field(Secret::new(s))))),
                hint(help),
            ]
            .spacing(5)
            .into(),
        )
    }
}

impl Scratch {
    pub(in crate::scratch) fn models(&self) -> View<'_> {
        use Control::*;
        let c = &self.connections;
        let active = &self.active.plan.route;
        let active_label = match active.provider.as_str() {
            "unconfigured" => None,
            "script" => Some(format!("Offline demo {}", active.model)),
            _ => Some(Panel::short_label(active)),
        };
        let mut content = column![
            active_label.map(|s| row![
                hint("Next reply"),
                text(s)
                    .size(14)
                    .font(STRONG)
                    .color(ACCENT)
                    .wrapping(Wrapping::WordOrGlyph)
            ]
            .align_y(Center)
            .spacing(10)),
            container(c.providers()).width(Fill).id("connection")
        ]
        .spacing(17);
        let service = c.service;
        let selected = !c.fields[Field::Model as usize].trim().is_empty();
        let form = selected.then(|| c.form().ok()).flatten();
        let cloud = form
            .as_ref()
            .is_some_and(|v| v.route.check(false).is_ok() && v.route.check(true).is_err());
        let local = self.active.prompts.applied_local && cloud;
        if let Some(provider) = service {
            if provider == Service::Custom {
                content = content.push(c.destination());
            } else {
                content = content.push(c.model_choices(provider));
            }
            if let Some(thinking) = c.thinking(provider) {
                content = content.push(thinking);
            }
            if let Some(key) = c.credentials(provider) {
                content = content.push(key);
            }
            if local && selected {
                let id = self.active.plan.revision;
                let reviewing = c.hosting == Some(id);
                let mut permission = column![
                    text("This preset allows local models only.")
                        .size(14)
                        .color(look::WARN),
                ]
                .spacing(6);
                if reviewing {
                    let name = self
                        .active
                        .prompts
                        .presets
                        .iter()
                        .find(|v| v.0 == self.active.preset)
                        .map(|v| v.1.as_str())
                        .unwrap_or("Current preset");
                    permission = permission.push(text(format!(
                        "Save a new revision of “{}” that allows hosted models? When you send, the provider can receive your prompts and conversation history. Local-only prompts stay protected.",
                        look::short(name, 48))).size(14).wrapping(Wrapping::WordOrGlyph))
                        .push(row![
                            button(text("Allow and save preset").size(14)).on_press(Change(AllowHosting(id))),
                            button(text("Presets").size(14)).style(look::ghost)
                                .on_press(Input::Section(settings::Page::Setup(prompts::Tab::Presets)))
                        ].spacing(8));
                } else {
                    permission = permission.push(hint(
                        "Review access to use this model, or just save it for later.",
                    ));
                }
                content = content.push(container(permission).width(Fill).id("hosting"));
            }
        }
        if service.is_some() || c.advanced {
            content = content.push(disclosure("Advanced", c.advanced, Advanced));
        }
        if c.advanced {
            if let Some(provider) = service
                && provider != Service::Custom
            {
                content = content.push(
                    column![
                        hint("Destination"),
                        text(&c.fields[Field::Destination as usize])
                            .size(14)
                            .wrapping(Wrapping::WordOrGlyph),
                        disclosure("Enter another model ID", c.manual, Manual),
                        c.manual.then(|| c.field(
                            Field::Model,
                            "Model ID",
                            "As listed by the provider"
                        )),
                    ]
                    .spacing(6),
                );
            }
            if service == Some(Service::OpenRouter) {
                content = content.push(c.router_panel());
            }
            content = content
                .push(container(c.delivery()).id("advanced"))
                .push(c.generation())
                .push(c.prices())
                .push(self.local_model_form());
        }
        if !c.list.is_empty() || c.saved {
            content = content.push(disclosure("Saved models", c.saved, Saved));
            if c.saved {
                content = content.push(container(self.saved_models()).id("saved"));
            }
        }
        let current = form.is_some_and(|entry| entry.route == *active && c.list.contains(&entry))
            && c.key.is_empty();
        let review = c.hosting == Some(self.active.plan.revision);
        let submit = if local {
            ReviewHosting(self.active.plan.revision)
        } else {
            Use
        };
        let primary = if current {
            "In use"
        } else if local && review {
            "Cancel review"
        } else if local {
            "Review access"
        } else if c.fields[Field::Model as usize] == active.model
            && c.fields[Field::Provider as usize] == active.provider
        {
            "Save changes"
        } else {
            "Use model"
        };
        let actions = service.map(|_| {
            row![
                hint(if !current && self.running() {
                    "Takes effect next turn"
                } else {
                    ""
                })
                .width(Fill),
                ((c.advanced || local) && !current && !review).then(|| button("Save only")
                    .style(look::ghost)
                    .on_press_maybe(selected.then_some(Change(Save)))),
                button(text(primary).font(STRONG))
                    .padding([9, 18])
                    .style(look::primary)
                    .on_press_maybe((selected && !current).then_some(Change(submit)))
            ]
            .spacing(8)
            .align_y(Center)
        });
        column![
            scrollable(
                container(content)
                    .width(Fill)
                    .padding(iced_wgpu::core::Padding {
                        right: 7.,
                        ..Default::default()
                    })
            )
            .id("settings-panel")
            .spacing(6)
            .height(Fill),
            actions,
        ]
        .height(Fill)
        .spacing(12)
        .into()
    }
}
