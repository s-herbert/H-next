use super::*;
use Control::*;
use h_call::store::Role as SpeakerRole;
use iced_widget::column;
use look::{Icon, icon, tooltip};

fn role_name(role: SpeakerRole) -> &'static str {
    match role {
        SpeakerRole::System => "System",
        SpeakerRole::Assistant => "Assistant",
        SpeakerRole::User => "User",
    }
}

pub(super) fn block_type(b: &Block) -> &'static str {
    match b.kind {
        Kind::History { .. } => "History",
        Kind::Group => "Group",
        Kind::CharacterMarker => "Character marker",
        Kind::Instruction { role, .. } if !b.options.character => role_name(role),
        Kind::Instruction { .. } => "Character",
    }
}

impl Scratch {
    pub(super) fn editor_view(&self) -> View<'_> {
        let draft = &self.active.draft;
        let histories = draft
            .base()
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::History { .. }))
            .count();
        let menu = (self.drawer_width() >= 660.).then(|| self.block_menu(histories));
        let Some(b) = draft.block() else {
            return row![menu, hint("Add a prompt or a history marker to begin.")]
                .spacing(14)
                .into();
        };
        let move_block = |glyph, delta, label: &'static str| {
            tooltip(
                button(icon(glyph))
                    .padding(7)
                    .on_press(Input::Prompt(Move(delta))),
                label,
                false,
            )
        };
        let mut header = row![
            text_input("Block name", &b.name).on_input(|s| Input::Prompt(Set(Field::Name, s))),
            move_block(Icon::Up, -1, "Move up"),
            move_block(Icon::Down, 1, "Move down")
        ]
        .spacing(6)
        .align_y(Center);
        if matches!(b.kind, Kind::History { .. }) {
            if !b.unrestricted() {
                header = header.push(cmd(
                    if self.compact() {
                        "Restore"
                    } else {
                        "Restore history"
                    },
                    RestoreHistory,
                ));
            }
            if histories > 1 {
                header = header.push(cmd("Remove duplicate", Delete).style(look::danger));
            }
        } else {
            header = header
                .push(toggle("On", b.enabled, Flag::Enabled))
                .push(cmd("Remove", Delete).style(look::danger));
        }
        let content: View = match b.kind {
            Kind::Instruction { role, .. } => self.write_prompt(b, Some(role)),
            Kind::History { .. } => self.write_prompt(b, None),
            Kind::Group => section(column![
                heading("Group"),
                hint("Move the group to move its members. Turning it off disables them. Removing it keeps the prompts and clears their group."),
                hint("In Organize, check the prompts you want to move, select this group and choose Into group."),
                cmd("Organize", Arrange(true)),
                cmd("Edit group rules", Show(Tab::Rules))
            ].spacing(10)).into(),
            Kind::CharacterMarker => section(column![
                heading("Character insertion point"),
                hint("Bring marked prompts here from a saved preset. You can then move each one anywhere in the stack."),
                cmd("Review characters", Show(Tab::Presets))
            ].spacing(10)).into()
        };
        row![
            menu,
            column![header, content].spacing(8).width(Fill).height(Fill)
        ]
        .spacing(if self.compact() { 10 } else { 16 })
        .height(Fill)
        .into()
    }

    pub(super) fn block_menu(&self, histories: usize) -> View<'_> {
        let d = &self.active.draft;
        let m = &self.active.prompts;
        let needle = m.filter.trim().to_lowercase();
        let matching = || {
            d.base().blocks.iter().filter(|b| {
                needle.is_empty()
                    || b.name.to_lowercase().contains(&needle)
                    || block_type(b).to_lowercase().contains(&needle)
                    || (!b.enabled && "off".contains(&needle))
            })
        };
        let pages = if needle.is_empty() {
            d.base().blocks.len()
        } else {
            matching().count()
        }
        .div_ceil(PAGE);
        let page = m.page.min(pages.saturating_sub(1));
        let mut stack = column![].spacing(6);
        if pages == 0 {
            stack = stack.push(hint("No matching prompts"));
        }
        for b in matching().skip(page * PAGE).take(PAGE) {
            let id = b.id;
            let selected = d.selected() == id;
            let title = if b.name.is_empty() {
                "Untitled".into()
            } else {
                short(&b.name, 46)
            };
            let note = format!(
                "{}{}{}{}",
                if b.group.is_some() { "↳ " } else { "" },
                block_type(b),
                if b.enabled { "" } else { "   ·   Off" },
                if b.options.pin.is_some() {
                    "   ·   Shared"
                } else {
                    ""
                }
            );
            let pick = button(
                column![
                    text(title).size(14).wrapping(Wrapping::WordOrGlyph),
                    text(note)
                        .size(12)
                        .color(if selected { look::ACCENT } else { look::MUTED })
                ]
                .spacing(2),
            )
            .width(Fill)
            .padding([7, 9]);
            // Checkboxes mean enable/disable on the main stack. Keep
            // selection checkboxes confined to the explicit Organize mode.
            let organize = m.tab == Tab::Stack && m.arrange;
            stack = stack.push(
                row![
                    organize.then(|| tooltip(
                        checkbox(m.marked_blocks.contains(&id))
                            .on_toggle(move |checked| Input::Prompt(Mark(id, checked)))
                            .size(16),
                        "Select for a group move",
                        false
                    )),
                    if selected {
                        pick.style(look::selected)
                    } else {
                        pick.style(look::ghost).on_press(Input::Prompt(Select(id)))
                    }
                ]
                .align_y(Center)
                .spacing(6),
            );
        }
        let mut menu = column![
            text_input("Filter prompts", &m.filter).on_input(|s| Input::Prompt(Filter(s))),
            (pages > 1).then(|| row![
                button("‹").on_press_maybe(
                    (page > 0).then_some(Input::Prompt(PageStack(page.saturating_sub(1))))
                ),
                text(format!("{} / {}", page + 1, pages)).size(14),
                button("›").on_press_maybe(
                    (page + 1 < pages).then_some(Input::Prompt(PageStack(page + 1)))
                )
            ]
            .spacing(8)
            .align_y(Center)),
            scrollable(stack).height(Fill).width(Fill).spacing(4),
        ]
        .height(Fill)
        .width(if m.tab == Tab::Stack {
            Fill
        } else if self.compact() {
            192.into()
        } else {
            238.into()
        })
        .spacing(8);
        if !m.marked_blocks.is_empty()
            && let Some(b) = d.block()
        {
            let eligible = !m.marked_blocks.contains(&b.id)
                && b.group.is_none_or(|id| !m.marked_blocks.contains(&id));
            let place = |label: &'static str, where_to| {
                button(text(label).size(14))
                    .padding([6, 8])
                    .on_press_maybe(eligible.then_some(Input::Prompt(Place(where_to))))
            };
            menu = menu
                .push(text(format!("Move {} to selection", m.marked_blocks.len())).size(13))
                .push(
                    row![
                        place("Before", BlockPlacement::Before),
                        place("After", BlockPlacement::After),
                        matches!(b.kind, Kind::Group)
                            .then(|| place("Into group", BlockPlacement::InGroup)),
                        cmd("Cancel", ClearMarks)
                    ]
                    .spacing(6)
                    .wrap(),
                );
        } else if m.tab == Tab::Prompts {
            menu = menu.push(
                cmd("Organize prompts", Arrange(true))
                    .width(Fill)
                    .style(look::ghost),
            );
        } else {
            let marker = d
                .base()
                .blocks
                .iter()
                .any(|b| matches!(b.kind, Kind::CharacterMarker));
            menu = menu
                .push(
                    row![
                        cmd(
                            "+ Prompt",
                            Add(Kind::Instruction {
                                role: SpeakerRole::System,
                                text: String::new()
                            })
                        )
                        .width(Fill),
                        cmd("+ Group", Add(Kind::Group)).width(Fill)
                    ]
                    .spacing(6),
                )
                .push(
                    row![
                        button(text("History").size(14))
                            .width(Fill)
                            .padding([6, 8])
                            .on_press_maybe((histories == 0).then(|| Input::Prompt(Add(
                                Kind::History {
                                    welcome: String::new()
                                }
                            )))),
                        button(text("Character").size(14))
                            .width(Fill)
                            .padding([6, 8])
                            .on_press_maybe(
                                (!marker).then_some(Input::Prompt(Add(Kind::CharacterMarker)))
                            )
                    ]
                    .spacing(6),
                );
        }
        menu.into()
    }

    fn write_prompt<'a>(&'a self, b: &'a Block, role: Option<SpeakerRole>) -> View<'a> {
        let panel = &self.active.prompts;
        let d = &self.active.draft;
        let literal = role.is_none();
        let mut tools = row![].spacing(6).align_y(Center);
        if let Some(role) = role {
            let next = match role {
                SpeakerRole::System => SpeakerRole::User,
                SpeakerRole::User => SpeakerRole::Assistant,
                SpeakerRole::Assistant => SpeakerRole::System,
            };
            tools = tools
                .push(tooltip(
                    cmd(role_name(role), Role(next)),
                    format!("Change role to {}", role_name(next)),
                    false,
                ))
                .push(toggle("Character", b.options.character, Flag::Character))
                .push(cmd("Copy", Duplicate));
        } else {
            tools = tools.push(hint("Opening text keeps {{variables}} literal."));
        }
        if !panel.search {
            tools = tools.push(cmd("Find", SearchBar(true)));
        }
        tools = tools.push(cmd(
            if self.compact() {
                "Rules"
            } else if literal {
                "History rules"
            } else {
                "Rules & variants"
            },
            Show(Tab::Rules),
        ));
        // Keep the editor at the same tree index as optional rows appear.
        let mut controls = column![tools.wrap()].spacing(6);
        if let Some(index) = d.variant() {
            let v = &b.options.variants[index];
            controls = controls.push(
                row![
                    text(format!(
                        "Variant   ·   {} / {}",
                        short(&v.provider, 14),
                        short(&v.model, 26)
                    ))
                    .size(14)
                    .color(look::ACCENT)
                    .width(Fill)
                    .wrapping(Wrapping::WordOrGlyph),
                    cmd("Default", Variant(None))
                ]
                .spacing(6)
                .align_y(Center),
            );
        }
        if panel.search {
            controls = controls
                .push(
                    row![
                        text_input("Find", &panel.needle)
                            .id("prompt-find")
                            .on_input(|s| Input::Prompt(Needle(s)))
                            .on_submit(Input::Prompt(FindText(false))),
                        cmd("Prev", FindText(true)),
                        cmd("Next", FindText(false)),
                        cmd("Close", SearchBar(false))
                    ]
                    .spacing(6)
                    .align_y(Center),
                )
                .push(
                    row![
                        text_input("Replace with", &panel.replacement)
                            .on_input(|s| Input::Prompt(Replacement(s)))
                            .on_submit(Input::Prompt(ReplaceText(false))),
                        cmd("Replace", ReplaceText(false)),
                        cmd("All", ReplaceText(true))
                    ]
                    .spacing(6)
                    .align_y(Center),
                );
        }
        let prefix = d.prefix();
        let mut names = std::collections::BTreeSet::new();
        if !literal {
            names.extend(
                panel
                    .values
                    .keys()
                    .chain(d.base().variables.keys())
                    .map(String::as_str)
                    .filter(|key| key.starts_with(prefix.unwrap_or_default())),
            );
        }
        let first = prefix.and_then(|_| names.first().map(|s| s.to_string()));
        let editor = text_editor(&d.content)
            .id("prompt-editor")
            .style(look::editor)
            .placeholder(if literal {
                "Optional opening message"
            } else {
                "Write an instruction. Type {{ to complete a variable."
            })
            .height(Fill)
            .padding(if self.compact() { 9 } else { 14 })
            .size(16)
            .on_action(Input::Edit)
            .key_binding(move |key| {
                if matches!(key.status, text_editor::Status::Focused { .. })
                    && matches!(
                        key.key,
                        iced_wgpu::core::keyboard::Key::Named(
                            iced_wgpu::core::keyboard::key::Named::Tab
                        )
                    )
                    && let Some(name) = &first
                {
                    return Some(text_editor::Binding::Custom(Input::Prompt(Complete(
                        name.clone(),
                    ))));
                }
                crate::editor::key(key, Input::Undo, Input::Redo)
            });
        let mut body = column![controls, editor].height(Fill).spacing(8);
        if !literal {
            let warning = d.warning(|key| {
                panel.values.contains_key(key) || d.base().variables.contains_key(key)
            });
            if !warning.is_empty() {
                body = body.push(
                    text(short(&warning, if self.compact() { 46 } else { 100 }))
                        .wrapping(Wrapping::WordOrGlyph)
                        .size(13)
                        .color(look::WARN),
                );
            }
            if names.is_empty() || (self.compact() && panel.search && prefix.is_none()) {
                return body.into();
            }
            let mut suggestions = row![hint(if prefix.is_some() {
                "Tab to complete"
            } else {
                "Insert"
            })]
            .align_y(Center)
            .spacing(6);
            for name in names.into_iter().take(5) {
                suggestions = suggestions.push(
                    cmd(
                        format!("{{{{{}}}}}", short(name, 28)),
                        Complete(name.to_owned()),
                    )
                    .padding([4, 7]),
                );
            }
            // Wrap whole suggestions on narrow windows. Two lines leave
            // editing room even with both search fields showing.
            body = body.push(
                container(scrollable(suggestions.wrap()).width(Fill).spacing(4)).max_height(60),
            );
        }
        body.into()
    }
}

#[test]
#[ignore = "offscreen GPU, synthetic prompt editor"]
fn compact_variant_keeps_focus_and_selection_when_search_opens() -> Result<()> {
    use crate::window::probe::Display;
    use Input::Prompt;
    let mut screen = Display::new(820, 560);
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    app.handle(Prompt(Show(Tab::Prompts)))?;
    app.handle(Prompt(NewVariant))?;
    app.handle(Prompt(Set(
        Field::VariantModel,
        "example-with-a-long-model-name".into(),
    )))?;
    app.active.draft.set_text("Address {{user}} directly. Ask what they'd like to explore.\nUse {{scene}} to establish a setting.");
    assert!(app.active.draft.find("explore", false));
    screen.frame(&mut app, Instant::now(), "compact-variant");
    screen.focus(&app, "prompt-editor");
    let cursor = app.active.draft.content.cursor();
    app.handle(Prompt(SearchBar(true)))?;
    let pixels = screen.editor(&app);
    assert_eq!(app.active.draft.content.cursor(), cursor);
    assert_eq!(app.active.prompts.needle, "explore");
    if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/ui-820-variant-search.png");
        image::save_buffer(path, &pixels, 820, 560, image::ColorType::Rgba8).unwrap();
    }
    app.handle(Prompt(SearchBar(false)))?;
    screen.editor(&app);
    assert_eq!(app.active.draft.content.cursor(), cursor);
    Ok(())
}
