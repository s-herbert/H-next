//! In-conversation prompt list. Quick changes and detailed edits operate
//! on the same ordered draft, selection, history and revision.
use super::*;
use Control::*;
use iced_wgpu::core::Padding;
use iced_widget::{Space, column, pick_list};
use look::{ACCENT, INK, Icon, MUTED, glyph, tooltip};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice(Id, String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

impl Scratch {
    pub(super) fn prompt_stack(&self) -> View<'_> {
        let panel = &self.active.prompts;
        let draft = &self.active.draft;
        let presets = panel
            .presets
            .iter()
            .map(|(_, name, id)| Choice(*id, short(name, 36)))
            .collect::<Vec<_>>();
        let selected = panel
            .presets
            .iter()
            .position(|(id, _, _)| *id == self.active.preset)
            .map(|i| presets[i].clone());
        let picker = row![
            pick_list(presets, selected, |v| Input::Prompt(Switch(v.0)))
                .placeholder("Select a preset")
                .style(look::select)
                .width(Fill)
                .padding([9, 12]),
            cmd("Presets", Show(Tab::Presets)).style(look::ghost)
        ]
        .spacing(6)
        .align_y(Center);

        let query = panel.filter.trim().to_lowercase();
        let blocks = &draft.base().blocks;
        let mut rows = column![].spacing(3);
        let matching = blocks.iter().enumerate().filter(|(_, b)| {
            query.is_empty()
                || b.name.to_lowercase().contains(&query)
                || editor::block_type(b).to_lowercase().contains(&query)
                || (!b.enabled && "off".contains(&query))
        });
        let count = matching.clone().count();
        let pages = count.div_ceil(PAGE).max(1);
        let page = panel.page.min(pages - 1);
        for (i, b) in matching.skip(page * PAGE).take(PAGE) {
            let id = b.id;
            let required = matches!(b.kind, Kind::History { .. });
            let title = if b.name.is_empty() {
                "Untitled".into()
            } else {
                short(&b.name, 42)
            };
            let label = button(
                column![
                    text(title)
                        .size(15)
                        .color(if b.enabled { INK } else { MUTED })
                        .wrapping(Wrapping::WordOrGlyph),
                    text(editor::block_type(b)).size(12).color(
                        if b.enabled && id == draft.selected() {
                            ACCENT
                        } else {
                            MUTED
                        }
                    )
                ]
                .spacing(1),
            )
            .style(look::ghost)
            .padding([6, 3])
            .width(Fill)
            .on_press(Input::Prompt(OpenBlock(id)));
            let shift = |icon, down, available: bool, tip: &'static str| {
                tooltip(
                    button(glyph(
                        icon,
                        16.,
                        if available {
                            MUTED
                        } else {
                            MUTED.scale_alpha(0.25)
                        },
                    ))
                    .style(look::ghost)
                    .padding(7)
                    .on_press_maybe(available.then_some(Input::Prompt(StepBlock(id, down)))),
                    tip,
                    false,
                )
            };
            let active: View = if required {
                tooltip(
                    glyph(Icon::Book, 18., MUTED),
                    "Conversation history stays on",
                    false,
                )
            } else {
                tooltip(
                    checkbox(b.enabled)
                        .size(18)
                        .on_toggle(move |on| Input::Prompt(EnableBlock(id, on))),
                    if b.enabled {
                        "Disable in draft"
                    } else {
                        "Enable in draft"
                    },
                    false,
                )
            };
            rows = rows.push(
                row![
                    Space::new().width(if b.group.is_some() { 17. } else { 0. }),
                    active,
                    label,
                    shift(Icon::Up, false, i > 0, "Move up"),
                    shift(Icon::Down, true, i + 1 < blocks.len(), "Move down"),
                ]
                .align_y(Center)
                .spacing(6)
                .padding(Padding {
                    right: 5.,
                    ..Default::default()
                }),
            );
        }
        if count == 0 {
            rows = rows.push(hint("No matching prompts"));
        }
        let filter = (blocks.len() > 6 || !query.is_empty() || pages > 1).then(|| {
            row![
                text_input("Filter prompts", &panel.filter)
                    .on_input(|v| Input::Prompt(Filter(v)))
                    .width(Fill),
                (page > 0).then(|| cmd("Prev", PageStack(page - 1))),
                (pages > 1).then(|| text(format!("{} / {pages}", page + 1)).size(13)),
                (page + 1 < pages).then(|| cmd("Next", PageStack(page + 1))),
            ]
            .spacing(6)
            .align_y(Center)
        });
        if panel.arrange {
            let count = blocks
                .iter()
                .filter(|b| matches!(b.kind, Kind::History { .. }))
                .count();
            return column![
                picker,
                row![
                    cmd("Back", Arrange(false)).style(look::ghost),
                    hint("Check prompts to move, then pick a destination.").width(Fill)
                ]
                .align_y(Center)
                .spacing(6),
                self.block_menu(count),
                button("Save preset")
                    .style(look::primary)
                    .on_press(Input::Save),
            ]
            .height(Fill)
            .spacing(8)
            .into();
        }
        let add = row![
            cmd(
                "+ Prompt",
                Add(Kind::Instruction {
                    role: h_call::store::Role::System,
                    text: String::new()
                })
            ),
            cmd("+ Group", Add(Kind::Group)),
            Space::new().width(Fill),
            cmd("Organize", Arrange(true)).style(look::ghost)
        ]
        .align_y(Center)
        .spacing(6);
        let footer = row![
            button("Undo").style(look::ghost).on_press(Input::Undo),
            button("Redo").style(look::ghost).on_press(Input::Redo),
            Space::new().width(Fill),
            button("Save preset")
                .style(look::primary)
                .on_press(Input::Save)
        ]
        .align_y(Center)
        .spacing(6);
        column![
            picker,
            filter,
            list(rows),
            add,
            hint("Open a prompt to edit. Save the preset to apply changes."),
            footer
        ]
        .height(Fill)
        .spacing(10)
        .into()
    }
}
