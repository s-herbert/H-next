//! Keep the activation, individual actions and startup permissions distinct.
//! All names, presets, limits and replay eligibility come from the host.
use super::{Control::*, Panel, Review};
use crate::plugins::View;
use crate::scratch::{Element, Fill, Id, Input, Renderer, Scratch, Snapshot, Theme, look};
use Input::Plugin;
use iced_wgpu::core::{Padding, alignment::Vertical::Center, text::Wrapping::WordOrGlyph};
use iced_widget::{column, pick_list, row, scrollable, slider, text};
use look::{button, heading, hint, section, text_input};

type Item<'a> = Element<'a, Input, Theme, Renderer>;

fn replay_action(
    action: &crate::tools::Repeat,
    reply: Id,
    state: &Snapshot,
) -> (&'static str, Option<Input>) {
    let Some(owner) = action.owner else {
        return ("Unavailable", None);
    };
    let label = if owner == crate::tools::VOICE_FX {
        if action.args["preset"].as_str() == Some(state.effect.key()) {
            "Turn off effect"
        } else {
            "Run again"
        }
    } else if owner != state.plugin.activation {
        return ("Unavailable", None);
    } else if state.plugin.busy {
        return ("Busy", None);
    } else {
        "Run again"
    };
    (label, Some(Plugin(Repeat(owner, reply, action.id))))
}

impl Scratch {
    pub(in crate::scratch) fn plugin_view(&self) -> Item<'_> {
        let panel = &self.plugins;
        let live = &self.state.plugin;
        let owner = live.activation;
        let mut body = column![].spacing(14);
        #[cfg(feature = "media")]
        {
            body = body.push(self.official_view());
        }
        if let Some(problem) = live.problem {
            body = body.push(section(
                column![
                    text(problem).color(look::WARN),
                    live.disable_unsaved
                        .then(|| button("Keep disabled on startup").on_press(Plugin(RetryDisable)))
                ]
                .spacing(10),
            ));
        }
        if let Some(doc) = &live.manifest {
            body = body.push(signal(doc, live, self.state.paused));
        } else if owner != 0 {
            body = body.push(section(
                row![
                    text("Starting plugin…").width(Fill),
                    button("Disable").on_press(Plugin(Disable(owner)))
                ]
                .align_y(Center),
            ));
        }
        if let Some(reply) = panel.target
            && !panel.repeats.is_empty()
        {
            body = body.push(panel.replay(reply, &self.state));
        }
        if let Some(doc) = &live.manifest {
            for spec in &doc.tools {
                if spec.name != doc.stop.tool {
                    body = body.push(panel.action(spec, live));
                }
            }
        }
        scrollable(
            body.push(panel.packages(live))
                .padding(Padding::new(0.).right(14).bottom(8)),
        )
        .id("settings-panel")
        .height(Fill)
        .into()
    }
}

fn signal<'a>(doc: &'a h_sdk::Manifest, live: &'a View, paused: bool) -> Item<'a> {
    let owner = live.activation;
    let mut controls = row![].spacing(8);
    for control in &doc.controls {
        controls = controls.push(
            button(text(&control.label).wrapping(WordOrGlyph)).on_press_maybe(
                (!live.busy)
                    .then(|| Plugin(Invoke(owner, control.tool.clone(), control.args.clone()))),
            ),
        );
    }
    section(
        column![
            row![
                heading(&doc.label).wrapping(WordOrGlyph).width(Fill),
                text("Enabled").color(look::ACCENT).size(13)
            ]
            .spacing(12)
            .align_y(Center),
            text(format!("Signal   ·   {}", live.status)).wrapping(WordOrGlyph),
            row![
                text("Gain"),
                slider(0..=1000, live.gain, move |v| Plugin(Gain(owner, v))),
                text(format!("{}%", live.gain / 10))
                    .color(look::ACCENT)
                    .width(48),
                text(format!("Peak {:.1}%", live.peak as f32 / 10.))
                    .size(13)
                    .color(look::MUTED)
                    .width(90)
            ]
            .spacing(12)
            .align_y(Center),
            row![
                button(if live.held {
                    "Resume signal"
                } else {
                    "Pause signal"
                })
                .on_press_maybe(live.can_hold.then_some(Plugin(Hold(owner, !live.held)))),
                button(if live.held { "End signal" } else { "Fade out" }).on_press_maybe(
                    (live.audible && !live.busy && !paused).then(|| {
                        Plugin(Invoke(owner, doc.stop.tool.clone(), serde_json::json!({})))
                    })
                ),
                hint("Gain saves automatically for this plugin.").width(Fill)
            ]
            .spacing(10)
            .align_y(Center),
            hint("Quick controls run immediately."),
            controls.wrap()
        ]
        .spacing(12),
    )
    .into()
}

impl Panel {
    fn action<'a>(&'a self, spec: &'a h_sdk::Tool, live: &View) -> Item<'a> {
        let mut body = column![
            row![
                heading(&spec.name).wrapping(WordOrGlyph).width(Fill),
                hint("Manual action")
            ]
            .spacing(10)
            .align_y(Center),
            text(&spec.description).wrapping(WordOrGlyph)
        ]
        .spacing(12);
        let mut args = serde_json::json!({});
        let mut valid = true;
        for (key, field) in &spec.fields {
            let name = spec.name.clone();
            let k = key.clone();
            let current = self
                .fields
                .get(&(name.clone(), k.clone()))
                .map(String::as_str)
                .unwrap_or("");
            let change = move |v| Plugin(Field(name.clone(), k.clone(), v));
            let input: Item<'_> = match &field.kind {
                h_sdk::Kind::Choice(options) => {
                    // An SDK choice is an identifier, so this can't hide a real value.
                    let default = "Use default";
                    let options = std::iter::once(default.to_owned())
                        .chain(options.iter().cloned())
                        .collect::<Vec<_>>();
                    let selected = if current.is_empty() { default } else { current };
                    if !current.is_empty() {
                        args[key] = current.into();
                    }
                    pick_list(options, Some(selected.to_owned()), move |v| {
                        change(if v == default { String::new() } else { v })
                    })
                    .width(158)
                    .padding(8)
                    .into()
                }
                kind => {
                    let example = match kind {
                        h_sdk::Kind::Number { min, max } => format!("{min} – {max}"),
                        h_sdk::Kind::Count => "Whole number".to_owned(),
                        _ if field.required => "Required".to_owned(),
                        _ => "Use default".to_owned(),
                    };
                    if !current.is_empty() {
                        if matches!(kind, h_sdk::Kind::Text { .. }) {
                            args[key] = current.into()
                        } else if let Ok(v) = current.trim().parse::<serde_json::Number>() {
                            args[key] = v.into()
                        } else {
                            valid = false
                        }
                    }
                    text_input(&example, current)
                        .on_input(change)
                        .width(158)
                        .into()
                }
            };
            body = body.push(
                row![
                    column![
                        text(key).wrapping(WordOrGlyph),
                        field.required.then(|| hint("Required"))
                    ]
                    .spacing(3)
                    .width(110),
                    input,
                    hint(&field.description).wrapping(WordOrGlyph).width(Fill)
                ]
                .spacing(12)
                .align_y(Center),
            );
        }
        let ready = valid && spec.accepts(&args);
        let message = if live.busy {
            Some("Waiting for the plugin…".to_owned())
        } else if ready {
            None
        } else if !spec.any_of.is_empty() && spec.any_of.iter().all(|k| args.get(k).is_none()) {
            Some(format!("Set {}.", spec.any_of.join(" or ")))
        } else {
            Some("Check the required values and ranges.".to_owned())
        };
        body = body.push(
            row![
                button("Run custom action")
                    .style(look::primary)
                    .on_press_maybe((!live.busy && ready).then(|| Plugin(Invoke(
                        live.activation,
                        spec.name.clone(),
                        args
                    )))),
                message.map(|m| text(m)
                    .wrapping(WordOrGlyph)
                    .size(13)
                    .color(look::MUTED)
                    .width(Fill))
            ]
            .spacing(12)
            .align_y(Center),
        );
        section(body).into()
    }

    fn replay(&self, reply: Id, state: &Snapshot) -> Item<'_> {
        let mut body = column![
            heading("Replay actions"),
            hint("Latest action for each tool on this branch. Reading or listening to a reply never repeats its actions.")
        ].spacing(12);
        for item in &self.repeats {
            let (label, action) = replay_action(item, reply, state);
            let source = if item.source == reply {
                "This reply"
            } else {
                "Earlier on this branch"
            };
            body = body.push(
                row![
                    column![
                        text(format!("{}   /   {}", item.package, item.tool)).wrapping(WordOrGlyph),
                        text(item.args.to_string())
                            .size(14)
                            .wrapping(WordOrGlyph)
                            .color(look::MUTED),
                        hint(source)
                    ]
                    .width(Fill)
                    .spacing(4),
                    button(label).on_press_maybe(action)
                ]
                .spacing(14)
                .align_y(Center),
            );
        }
        if self.repeats.iter().any(|item| item.owner.is_none()) {
            body = body.push(hint("Replay requires an available tool, compatible arguments and permission in the current preset."));
        }
        section(body).id("plugin-replay").into()
    }

    fn packages<'a>(&'a self, live: &'a View) -> Item<'a> {
        let owner = live.activation;
        let mut body = column![
            heading("Local packages"),
            hint("Installation leaves the plugin off. Enabling runs its code now and whenever this profile opens. Only one plugin can use stereo output at a time. Allow model actions separately in Tools for each preset.")
        ].spacing(14);
        if live.catalog_unavailable {
            if self.resetting {
                body = body
                    .push(text("Discard the saved plugin list and all startup permissions? Package files, gain settings and conversation history will remain. Review and reinstall each trusted package to use it again."))
                    .push(row![
                        button("Discard plugin list").style(look::danger).on_press(Plugin(ResetCatalog)),
                        button("Cancel").on_press(Plugin(Cancel))
                    ].spacing(8));
            } else {
                body = body.push(button("Reset plugin list…").on_press(Plugin(ReviewReset)));
            }
        } else if self.busy() {
            body = body.push(text("Checking local files…"))
        } else if let Some(review) = &self.review {
            body = body.push(self.package_review(review, live))
        } else if let Some(id) = &self.removing {
            body = body
                .push(
                    text(format!(
                        "Uninstall {id}? Conversation history and preset overrides will remain."
                    ))
                    .wrapping(WordOrGlyph),
                )
                .push(
                    row![
                        button("Uninstall and keep gain")
                            .style(look::danger)
                            .on_press(Plugin(Uninstall(id.clone(), false))),
                        button("Uninstall and reset gain")
                            .style(look::danger)
                            .on_press(Plugin(Uninstall(id.clone(), true))),
                        button("Cancel").on_press(Plugin(Cancel))
                    ]
                    .spacing(8)
                    .wrap(),
                );
        } else {
            if self.list.is_empty() {
                body = body.push(text("No plugins installed."));
            }
            for package in &self.list {
                let m = &package.manifest;
                let active = live.manifest.as_ref().is_some_and(|d| d.id == m.id);
                let mut group = row![
                    column![
                        text(&m.label).wrapping(WordOrGlyph),
                        text(format!("{}   ·   {}", m.id, m.version))
                            .size(13)
                            .color(look::MUTED)
                            .wrapping(WordOrGlyph)
                    ]
                    .spacing(4)
                    .width(Fill)
                ]
                .spacing(8)
                .align_y(Center);
                if active {
                    group = group
                        .push(text("Enabled").color(look::ACCENT).size(13))
                        .push(button("Reload").on_press(Plugin(Reload(owner, m.id.clone()))))
                        .push(button("Disable").on_press(Plugin(Disable(owner))))
                } else {
                    group = group
                        .push(
                            button(if m.compatible() {
                                "Enable"
                            } else {
                                "Incompatible"
                            })
                            .on_press_maybe(
                                (owner == 0 && m.compatible())
                                    .then(|| Plugin(Enable(m.id.clone()))),
                            ),
                        )
                        .push(
                            button("Uninstall…").style(look::danger).on_press_maybe(
                                (owner == 0 || live.manifest.is_some())
                                    .then(|| Plugin(Remove(m.id.clone()))),
                            ),
                        );
                }
                body = body.push(group);
            }
            body = body.push(button("Review a local package…").on_press(Plugin(Choose)));
        }
        section(body).id("packages").into()
    }

    fn package_review<'a>(&self, review: &'a Review, live: &View) -> Item<'a> {
        let m = &review.package.manifest;
        let replacing = self.list.iter().any(|p| p.manifest.id == m.id);
        let blocked = live.manifest.as_ref().is_some_and(|d| d.id == m.id);
        let capabilities = m
            .capabilities
            .iter()
            .map(|cap| match cap {
                h_sdk::Capability::StereoPair => "Stereo output",
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut body = column![
            heading(&m.label).wrapping(WordOrGlyph),
            text(format!(
                "{}   ·   {}   ·   SDK {}–{}",
                m.id, m.version, m.sdk_min, m.sdk_max
            ))
            .wrapping(WordOrGlyph),
            text(&m.summary).wrapping(WordOrGlyph),
            text(format!("Source   {}", review.source.display())).wrapping(WordOrGlyph),
            text(format!("SHA-256   {}", review.package.fingerprint))
                .size(13)
                .color(look::MUTED)
                .wrapping(WordOrGlyph),
            text(format!(
                "{}   ·   Variable   {}",
                capabilities,
                m.variable()
            ))
            .wrapping(WordOrGlyph)
        ]
        .spacing(12);
        for tool in &m.tools {
            body = body.push(
                column![
                    text(format!(
                        "{}{}",
                        tool.name,
                        if tool.replayable {
                            "   ·   Replayable"
                        } else {
                            ""
                        }
                    ))
                    .wrapping(WordOrGlyph),
                    hint(&tool.description).wrapping(WordOrGlyph)
                ]
                .spacing(4),
            );
        }
        body = body.push(text("This executable can access your computer and files. The checksum detects changes. It cannot verify who wrote the code. Install only from a source you trust.").color(look::WARN));
        if !m.compatible() {
            body = body.push(text("Incompatible SDK or package format.").color(look::WARN));
        }
        if blocked {
            body = body.push(text("Disable the installed copy first.").color(look::WARN));
        }
        body.push(
            row![
                button(if replacing {
                    "Replace installed version"
                } else {
                    "Install disabled"
                })
                .style(look::primary)
                .on_press_maybe((!blocked && m.compatible()).then_some(Plugin(Install))),
                button("Cancel").on_press(Plugin(Cancel))
            ]
            .spacing(8),
        )
        .into()
    }
}

#[test]
fn replay_uses_the_displayed_reply_and_marks_an_active_effect_as_a_toggle() {
    let mut action = crate::tools::Repeat {
        id: 9,
        source: 2,
        package: "core".into(),
        tool: "voice_fx".into(),
        args: serde_json::json!({"preset": "ethereal"}),
        owner: Some(crate::tools::VOICE_FX),
    };
    let mut state = Snapshot::default();
    assert_eq!(replay_action(&action, 5, &state).0, "Run again");
    state.effect = h_call::voice_fx::Preset::Ethereal;
    let (label, message) = replay_action(&action, 5, &state);
    assert_eq!(label, "Turn off effect");
    assert!(matches!(
        message,
        Some(Plugin(Repeat(crate::tools::VOICE_FX, 5, 9)))
    ));

    action.owner = None;
    assert!(replay_action(&action, 5, &state).1.is_none());
    action.owner = Some(73);
    assert!(replay_action(&action, 5, &state).1.is_none());
    state.plugin.activation = 73;
    state.plugin.busy = true;
    assert!(replay_action(&action, 5, &state).1.is_none());
    state.plugin.busy = false;
    assert!(matches!(
        replay_action(&action, 5, &state).1,
        Some(Plugin(Repeat(73, 5, 9)))
    ));
}
