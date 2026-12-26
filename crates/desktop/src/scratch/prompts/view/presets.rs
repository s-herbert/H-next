use super::*;
use Control::*;
use iced_widget::column;

impl Scratch {
    pub(super) fn presets_view(&self) -> View<'_> {
        let v = &self.active;
        let p = &v.prompts;
        let doc = v.draft.base();
        let marker = doc
            .blocks
            .iter()
            .any(|b| matches!(b.kind, Kind::CharacterMarker));
        let marked = doc.blocks.iter().filter(|b| b.options.character).count();
        let mut body = column![section(column![
            heading("Current preset"),
            hint("Saving creates a revision and applies it here. Other conversations keep their selected revisions."),
            toggle("Require local inference for the whole preset", doc.local_only, Flag::StackLocal),
            row![
                text_input("Preset name", &p.preset_name).on_input(|s| Input::Prompt(Name(s))),
                cmd("Rename", Rename)
            ].spacing(8).align_y(Center),
            row![
                cmd("Save a copy", Copy(false)),
                cmd("New preset", Copy(true)),
                cmd(if p.retire { "Confirm retirement" } else { "Retire" }, Retire(p.retire)).style(look::danger)
            ].spacing(8).wrap(),
            if p.retire {
                text("Retiring this preset requires a replacement in every conversation using it.").size(13).color(look::WARN)
            } else {
                hint("Rename changes the name throughout this profile. New presets and copies use the name above and switch this conversation immediately.")
            }
        ].spacing(10))].spacing(14);
        if let Some(proposed) = &p.marked {
            body = body.push(section(column![
                heading("Review character changes"),
                text(&proposed.description).wrapping(Wrapping::WordOrGlyph),
                hint("Shared pins and group conditions travel with these prompts. The other instructions, speaker and history stay in place. Save the preset to apply this draft."),
                row![cmd("Apply to draft", ApplyMarked).style(look::primary), cmd("Cancel", CancelMarked)].spacing(10)
            ].spacing(10)));
        } else if marker || marked > 0 {
            let note = doc
                .character_source
                .as_ref()
                .map_or(String::new(), |s| format!("   ·   from r{}", s.revision));
            let mut character = column![
                heading("Character"),
                text(format!("{marked} marked prompts{note}"))
                    .color(look::MUTED)
                    .size(14)
            ]
            .spacing(10);
            if marker {
                character = character.push(
                    row![
                        text_input("Earlier revision number", &p.earlier)
                            .on_input(|s| Input::Prompt(CharacterRevision(s))),
                        cmd("Review revision", ReviewEarlier),
                        (marked > 0)
                            .then(|| cmd("Remove set", ReviewMarked(None)).style(look::danger))
                    ]
                    .spacing(8)
                    .align_y(Center),
                );
            } else {
                character = character.push(hint(
                    "Add a Character insertion point in Prompts to swap these instructions.",
                ));
            }
            body = body.push(section(character));
        }
        let picker = &p.pickers[Catalog::Presets as usize];
        let mut saved = column![
            heading("Switch for the next turn"),
            picker.search(Catalog::Presets, "Find a preset")
        ]
        .spacing(10);
        for (preset, name, rev) in picker.visible(&p.presets) {
            let note = if v.plan.revision == *rev {
                "Applied"
            } else if v.preset == *preset {
                "Use latest"
            } else {
                "Use"
            };
            let pick = button(
                text(format!("{note}   ·   {name}     r{rev}")).wrapping(Wrapping::WordOrGlyph),
            )
            .width(Fill);
            saved = saved.push(
                row![
                    if *rev == v.plan.revision {
                        pick.style(look::selected)
                    } else {
                        pick.on_press(Input::Prompt(Switch(*rev)))
                    },
                    marker.then(|| cmd("Review character", ReviewMarked(Some(*rev))))
                ]
                .spacing(10)
                .align_y(Center),
            );
            for ((_, base), _) in p
                .unsaved
                .range((*preset, Id::MIN)..=(*preset, Id::MAX))
                .filter(|((_, old), _)| old != rev)
            {
                saved = saved.push(cmd(
                    format!("Resume draft   ·   {name}   ·   based on r{base}"),
                    Switch(*base),
                ));
            }
        }
        list(body.push(section(saved)).push(self.shared_prompts()))
    }

    fn shared_prompts(&self) -> View<'_> {
        let v = &self.active;
        let p = &v.prompts;
        let mut shared = column![
            heading("Shared prompts"),
            hint("Publish wording for other presets in this profile. Each preset keeps its pinned revision until you adopt an update. Detach creates an independent prompt.")
        ].spacing(10);
        if let Some(b) = v
            .draft
            .block()
            .filter(|b| matches!(b.kind, Kind::Instruction { .. }))
        {
            let pin = b.options.pin;
            let newer = p.updates.iter().any(|(id, _)| *id == b.id);
            shared = shared
                .push(
                    text(format!(
                        "{}   ·   {}",
                        b.name,
                        pin.map_or("Private".to_owned(), |n| format!("Pinned r{n}"))
                    ))
                    .wrapping(Wrapping::WordOrGlyph)
                    .color(look::ACCENT),
                )
                .push(
                    row![
                        cmd(
                            if pin.is_some() {
                                "Publish update"
                            } else {
                                "Share prompt"
                            },
                            Share
                        ),
                        pin.map(|_| cmd("Detach", Detach)),
                        newer.then(|| cmd("Adopt latest and save", Update(Some(b.id)))
                            .style(look::primary))
                    ]
                    .spacing(8)
                    .wrap(),
                );
        } else {
            shared = shared.push(hint("Select an instruction in Prompts to share it."));
        }
        if !p.updates.is_empty() {
            shared = shared.push(
                cmd(
                    format!("Adopt all updates ({}) and save preset", p.updates.len()),
                    Update(None),
                )
                .style(look::primary),
            );
        }
        let picker = &p.pickers[Catalog::Shared as usize];
        if !picker.filter.is_empty() || picker.pages() > 1 {
            shared = shared.push(picker.search(Catalog::Shared, "Find a shared prompt"));
        }
        for (id, name) in picker.visible(&p.pins) {
            shared = shared.push(cmd(format!("Link {name}   ·   r{id}"), Link(*id)));
        }
        section(shared).id("shared").into()
    }
}
