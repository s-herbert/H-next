use super::*;
use iced_wgpu::core::{Alignment::Center, text::Wrapping};
use iced_widget::{Button, checkbox, column, slider};
use look::{button, heading, hint, section, short, text_input};

mod editor;
mod presets;
mod rules;
mod stack;
mod variables;

type View<'a> = Element<'a, Input, Theme, Renderer>;

impl Picker {
    fn search(&self, catalog: Catalog, label: &'static str) -> View<'_> {
        let pages = self.pages();
        row![
            text_input(label, &self.filter)
                .on_input(move |s| Input::Prompt(Control::FilterSaved(catalog, s)))
                .width(Fill),
            (pages > 1).then(|| row![
                button("Previous").on_press_maybe(
                    (self.page > 0).then_some(Input::Prompt(Control::PageSaved(catalog, -1)))
                ),
                text(format!("{} / {pages}", self.page + 1)),
                button("Next").on_press_maybe(
                    (self.page + 1 < pages)
                        .then_some(Input::Prompt(Control::PageSaved(catalog, 1)))
                )
            ]
            .align_y(Center)
            .spacing(8)),
            self.rows.is_empty().then(|| hint("No matches"))
        ]
        .align_y(Center)
        .spacing(8)
        .into()
    }
}

fn cmd<'a>(label: impl Into<String>, action: Control) -> Button<'a, Input, Theme, Renderer> {
    button(text(label.into()).size(14).wrapping(Wrapping::WordOrGlyph))
        .padding([6, 9])
        .on_press(Input::Prompt(action))
}

fn toggle(label: &str, on: bool, flag: Flag) -> View<'_> {
    checkbox(on)
        .label(label)
        .on_toggle(move |on| Input::Prompt(Control::Toggle(flag, on)))
        .into()
}

fn list<'a>(body: impl Into<View<'a>>) -> View<'a> {
    scrollable(body)
        .id("settings-panel")
        .height(Fill)
        .width(Fill)
        .spacing(6)
        .into()
}

impl Scratch {
    pub(crate) fn setup_view(&self) -> View<'_> {
        let v = &self.active;
        let tab = v.prompts.tab;
        let body = match tab {
            Tab::Model => return self.models(),
            Tab::TextRules => return self.prose_view(),
            Tab::Tools => self.tools_view(),
            Tab::Stack => return self.prompt_stack(),
            Tab::Prompts => self.editor_view(),
            Tab::Rules => self.rules_view(),
            Tab::Variables => self.variables_view(),
            Tab::Presets => self.presets_view(),
            Tab::Preview => self.inspection_view(),
        };
        if self.drawer_width() < 660. {
            return column![
                body,
                row![
                    button("Undo")
                        .padding(6)
                        .style(look::ghost)
                        .on_press(Input::Undo),
                    button("Redo")
                        .padding(6)
                        .style(look::ghost)
                        .on_press(Input::Redo),
                    look::tooltip(
                        button(look::icon(look::Icon::Left))
                            .padding(4)
                            .style(look::ghost)
                            .on_press(Input::Revision(-1)),
                        "Older revision",
                        true
                    ),
                    text(format!("r{}", v.browsing.unwrap_or(v.plan.revision)))
                        .size(13)
                        .color(look::MUTED),
                    look::tooltip(
                        button(look::icon(look::Icon::Right))
                            .padding(4)
                            .style(look::ghost)
                            .on_press(Input::Revision(1)),
                        "Newer revision",
                        true
                    ),
                    iced_widget::Space::new().width(Fill),
                    (tab != Tab::Preview).then(|| button("Preview")
                        .padding(6)
                        .style(look::ghost)
                        .on_press(Input::Preview)),
                    button("Save preset")
                        .style(look::primary)
                        .on_press(Input::Save),
                ]
                .align_y(Center)
                .spacing(6)
            ]
            .spacing(10)
            .height(Fill)
            .into();
        }
        // The applied name comes from the catalog, never the rename field.
        let preset = v.prompts.presets.iter().find(|(id, _, _)| *id == v.preset);
        let name = preset.map_or_else(
            || "Retired preset".to_owned(),
            |(_, name, _)| short(name, if self.compact() { 14 } else { 32 }),
        );
        let origin = v
            .browsing
            .map_or(String::new(), |n| format!("   ·   Draft r{n}"));
        let action =
            |s: &'static str, input| button(text(s).size(14)).padding([6, 9]).on_press(input);
        column![
            body,
            row![
                column![
                    text(name).size(14).wrapping(Wrapping::WordOrGlyph),
                    text(format!("Applied r{}{origin}", v.plan.revision))
                        .size(13)
                        .color(look::MUTED)
                ]
                .width(Fill),
                action("Undo", Input::Undo),
                action("Redo", Input::Redo),
                look::tooltip(
                    action("Older", Input::Revision(-1)),
                    "Load an older revision into the draft",
                    true
                ),
                look::tooltip(
                    action("Newer", Input::Revision(1)),
                    "Load a newer revision into the draft",
                    true
                ),
                (tab != Tab::Preview).then(|| action("Preview", Input::Preview)),
                look::tooltip(
                    button("Save preset")
                        .style(look::primary)
                        .on_press(Input::Save),
                    "Save a new revision and apply it to this conversation",
                    true
                )
            ]
            .align_y(Center)
            .spacing(if self.compact() { 5 } else { 8 })
        ]
        .spacing(12)
        .height(Fill)
        .into()
    }

    fn inspection_view(&self) -> View<'_> {
        let v = &self.active;
        let actions = row![
            button("Preview next send").on_press(Input::Preview),
            button("Preview retry").on_press_maybe(
                v.deck
                    .get(v.index)
                    .map(|_| Input::Prompt(Control::RetryPreview))
            ),
            cmd("Compare with applied", Control::Compare),
            cmd("Check variables", Control::CheckVariables)
        ]
        .align_y(Center)
        .spacing(8)
        .wrap();
        let mut body = column![].height(Fill).spacing(12);
        if v.preview.is_empty() {
            body = body.push(section(column![
                heading("Preview the prompt"),
                hint("Preview uses the draft preset, selected model and saved conversation variables. Nothing is sent."),
                actions,
                hint("Preview a retry from the displayed pair, compare the draft with the applied revision or check variable references throughout this preset.")
            ].spacing(12)));
        } else {
            body = body.push(actions).push(self.report_page());
        }
        body.into()
    }

    fn tools_view(&self) -> View<'_> {
        use Control::*;
        let doc = self.active.draft.base();
        let entries = &self.active.prompts.tools;
        let mut body = column![
            hint("Save the preset to apply permissions and wording. Empty fields use the tool’s defaults."),
            text("Blocking takes effect immediately across all presets, including pending model actions.").size(14).color(look::WARN)
        ].spacing(12);
        for t in entries {
            let key = t.key();
            let prefs = doc.tools.get(&key).cloned().unwrap_or_default();
            let target = key.clone();
            let block = key.clone();
            let rename = key.clone();
            let describe = key.clone();
            let mut tool = column![
                row![
                    heading(&t.spec.name)
                        .wrapping(Wrapping::WordOrGlyph)
                        .width(Fill),
                    hint(&t.package).wrapping(Wrapping::WordOrGlyph)
                ]
                .align_y(Center)
                .spacing(8),
                row![
                    checkbox(prefs.enabled)
                        .label("Allow in this preset")
                        .on_toggle(move |on| Input::Prompt(Allow(target.clone(), on))),
                    checkbox(self.active.prompts.blocked.contains(&key))
                        .label("Block in all presets")
                        .on_toggle(move |on| Input::Prompt(BlockTool(block.clone(), on))),
                ]
                .spacing(18)
                .wrap(),
                row![
                    hint("Name for model").width(124),
                    text_input(&t.spec.name, &prefs.model_name)
                        .on_input(move |s| Input::Prompt(ToolName(rename.clone(), s))),
                    cmd("Reset wording", ResetTool(key.clone())),
                ]
                .spacing(8)
                .align_y(Center),
                row![
                    hint("Description").width(124),
                    column![
                        text_input("Use default wording", &prefs.description)
                            .on_input(move |s| Input::Prompt(Describe(describe.clone(), None, s))),
                        hint(&t.spec.description).wrapping(Wrapping::WordOrGlyph)
                    ]
                    .spacing(4)
                ]
                .spacing(8)
            ]
            .spacing(10);
            for (field, f) in &t.spec.fields {
                let k = field.clone();
                let target = key.clone();
                let value = prefs.fields.get(field).map_or("", String::as_str);
                tool = tool.push(
                    row![
                        hint(field).width(124).wrapping(Wrapping::WordOrGlyph),
                        column![
                            text_input("Use default wording", value).on_input(move |s| {
                                Input::Prompt(Describe(target.clone(), Some(k.clone()), s))
                            }),
                            hint(&f.description).wrapping(Wrapping::WordOrGlyph)
                        ]
                        .spacing(4)
                    ]
                    .spacing(8),
                );
            }
            body = body.push(section(tool));
        }
        for key in doc
            .tools
            .keys()
            .filter(|key| !entries.iter().any(|e| e.key() == **key))
        {
            body = body.push(section(
                row![
                    text(format!("{key}   ·   Unavailable here. Settings kept.")).width(Fill),
                    cmd("Reset wording", ResetTool(key.clone()))
                ]
                .spacing(8)
                .align_y(Center),
            ));
        }
        list(body)
    }
}
