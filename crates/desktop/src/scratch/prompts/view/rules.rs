use super::*;
use Control::*;
use iced_widget::column;

fn field(label: &'static str, value: &str, f: Field) -> View<'static> {
    let placeholder = match f {
        Field::Require => "All of these tags",
        Field::Exclude => "Any of these tags",
        Field::Xml => "Optional tag name",
        Field::Limit => "Full branch",
        Field::Ranges => "Message ranges to leave out",
        Field::Continue => "Please continue.",
        Field::Steering => "Please take this in a new direction.",
        Field::VariantProvider | Field::VariantModel => "Match a saved connection",
        _ => "",
    };
    row![
        hint(label).width(142),
        text_input(placeholder, value).on_input(move |s| Input::Prompt(Set(f, s)))
    ]
    .spacing(10)
    .align_y(Center)
    .into()
}

fn count(label: &'static str, n: usize, f: Field) -> View<'static> {
    let v = n.min(128) as u32;
    row![
        hint(label).width(142),
        slider(0..=128, v, move |n| Input::Prompt(Set(f, n.to_string()))),
        text(n.to_string()).width(50)
    ]
    .spacing(10)
    .align_y(Center)
    .into()
}

impl Scratch {
    pub(super) fn rules_view(&self) -> View<'_> {
        let d = &self.active.draft;
        let Some(b) = d.block() else {
            return cmd("Choose a prompt", Show(Tab::Prompts)).into();
        };
        let mut body = column![
            row![
                text(format!("{}   ·   {}", editor::block_type(b), b.name))
                    .size(17)
                    .width(Fill)
                    .color(look::ACCENT)
                    .wrapping(Wrapping::WordOrGlyph),
                cmd("Back to prompts", Show(Tab::Prompts))
            ]
            .spacing(10)
            .align_y(Center)
        ]
        .spacing(14);
        if matches!(b.kind, Kind::Instruction { .. } | Kind::Group) {
            let mut rules = column![
                heading("Conditions"),
                field("Required tags", &b.require.join(", "), Field::Require),
                field("Excluded tags", &b.exclude.join(", "), Field::Exclude),
                hint("Separate tags with commas. Automatic tags include in-sidequest, video-playing, listening-playing and audio-playing.")
            ].spacing(10);
            if matches!(b.kind, Kind::Instruction { .. }) {
                rules = rules.push(field("XML wrapper", &b.options.xml, Field::Xml));
                let mut groups = row![if b.group.is_none() {
                    button("Ungrouped").style(look::selected)
                } else {
                    button("Ungrouped").on_press(Input::Prompt(Group(None)))
                }]
                .spacing(6);
                let available = d
                    .base()
                    .blocks
                    .iter()
                    .filter(|v| matches!(v.kind, Kind::Group));
                let show_groups = b.group.is_some() || available.clone().next().is_some();
                for p in available {
                    let pick = button(text(&p.name).wrapping(Wrapping::WordOrGlyph));
                    groups = groups.push(if b.group == Some(p.id) {
                        pick.style(look::selected)
                    } else {
                        pick.on_press(Input::Prompt(Group(Some(p.id))))
                    });
                }
                if show_groups {
                    rules = rules.push(hint("Group")).push(groups.wrap());
                }
            }
            body = body.push(section(rules).padding(if self.compact() { 12 } else { 16 }));
        }
        if matches!(b.kind, Kind::History { .. }) {
            let limit = if b.options.limit == 0 {
                String::new()
            } else {
                b.options.limit.to_string()
            };
            body = body.push(section(column![
                heading("Conversation history"),
                field("Last messages", &limit, Field::Limit),
                field("Omit ranges", &b.options.hidden_ranges, Field::Ranges),
                hint("Leave the message limit blank to keep the full branch. Ranges count visible messages in the window, starting at zero."),
                field("XML wrapper", &b.options.xml, Field::Xml)
            ].spacing(10))).push(section(column![
                heading("Message templates"),
                field("Continue", &b.options.continue_message, Field::Continue),
                field("Change direction", &b.options.steering_message, Field::Steering),
                hint("Leave a field blank to use the default text shown.")
            ].spacing(10)));
        }
        if matches!(b.kind, Kind::CharacterMarker) {
            body = body.push(section(
                column![
                    heading("Character insertion point"),
                    hint("Use Presets to bring marked prompts into the draft."),
                    cmd("Open presets", Show(Tab::Presets))
                ]
                .spacing(10),
            ));
        }
        if matches!(b.kind, Kind::Instruction { .. }) {
            let mut trigger = column![toggle(
                "Trigger by keywords",
                b.condition.is_some(),
                Flag::Conditional
            )]
            .spacing(12);
            if let Some(c) = &b.condition {
                trigger = trigger
                    .push(field("Keywords", &c.keywords, Field::Keywords))
                    .push(count("Scan depth", c.depth, Field::Depth))
                    .push(count("Sticky turns", c.sticky, Field::Sticky))
                    .push(count("Cooldown turns", c.cooldown, Field::Cooldown))
                    .push(field(
                        "Recursion depth",
                        &c.recursion_depth.map(|n| n.to_string()).unwrap_or_default(),
                        Field::Recursion,
                    ))
                    .push(
                        row![
                            toggle(
                                "Prevent triggering others",
                                c.prevent_recursion,
                                Flag::Prevent
                            ),
                            toggle("Ignore recursive hits", c.exclude_recursion, Flag::Exclude)
                        ]
                        .spacing(16)
                        .wrap(),
                    );
            }
            body = body
                .push(section(trigger).padding(if self.compact() { 12 } else { 16 }))
                .push(self.variants(b));
        }
        list(body)
    }

    fn variants<'a>(&'a self, b: &'a Block) -> View<'a> {
        let selected = self.active.draft.variant();
        let mut variants = column![
            row![
                heading("Model variants").width(Fill),
                cmd("Add variant", NewVariant)
            ].align_y(Center).spacing(8),
            hint("An exact provider and model match selects a variant. Otherwise the default applies. Local restrictions still block hosted requests."),
            toggle("Keep the default instruction local", b.options.local_only, Flag::Local),
        ].spacing(10);
        let mut choices = row![if selected.is_none() {
            button("Default").style(look::selected)
        } else {
            button("Default").on_press(Input::Prompt(Variant(None)))
        }]
        .spacing(6);
        for (i, opt) in b.options.variants.iter().enumerate() {
            let label = format!("{} / {}", opt.provider, opt.model);
            let button = button(text(label).size(14).wrapping(Wrapping::WordOrGlyph));
            choices = choices.push(if selected == Some(i) {
                button.style(look::selected)
            } else {
                button.on_press(Input::Prompt(Variant(Some(i))))
            });
        }
        if !b.options.variants.is_empty() {
            variants = variants.push(choices.wrap());
        }
        if let Some(i) = selected {
            let v = &b.options.variants[i];
            variants = variants
                .push(field("Provider ID", &v.provider, Field::VariantProvider))
                .push(field("Exact model ID", &v.model, Field::VariantModel))
                .push(toggle(
                    "Keep this variant local",
                    v.local_only,
                    Flag::VariantLocal,
                ))
                .push(
                    row![
                        cmd("Edit variant text", Show(Tab::Prompts)),
                        cmd("Remove variant", DropVariant).style(look::danger)
                    ]
                    .spacing(10),
                );
        } else {
            variants = variants.push(cmd("Edit default text", Show(Tab::Prompts)));
        }
        section(variants).id("variants").into()
    }
}
