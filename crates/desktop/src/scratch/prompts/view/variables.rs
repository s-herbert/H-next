use super::*;
use Control::*;
use iced_widget::column;
use std::collections::BTreeSet;

// The same precedence as preview: the selected draft choice sits over the
// saved conversation and sampled context. A staged conversation edit must
// not masquerade as a value the model can already receive.
fn source(panel: &Panel, key: &str) -> &'static str {
    match panel.sources.get(key) {
        Some(VariableSource::Plugin) => return "Plugin",
        Some(VariableSource::Conversation) => return "Conversation",
        Some(VariableSource::App) => (),
        None => return "",
    }
    match key {
        "user" => "App default",
        "time" | "weekday" => "Local clock",
        "idle" | "idle_sq" => "Branch timing",
        "sq.name" | "sq.phases" | "sq.totalMsgs" => "Sidequest",
        _ => match key.split('.').next() {
            Some("window") => "Window",
            Some("playback") => "Playback",
            Some("tts") => "Speech",
            Some("captions") => "Captions",
            Some("video") => "Video player",
            Some("listening") => "Listening queue",
            Some("audio") => "Audio player",
            _ => "App",
        },
    }
}

fn matches_filter(panel: &Panel, key: &str, preset: bool, query: &str) -> bool {
    query.is_empty()
        || key.to_lowercase().contains(query)
        || source(panel, key).to_lowercase().contains(query)
        || (preset && "preset".contains(query))
        || (panel.call_vars.contains_key(key) && "conversation".contains(query))
}

fn value(s: &str) -> View<'_> {
    if s.is_empty() {
        hint("Empty").width(Fill).into()
    } else {
        text(s).wrapping(Wrapping::WordOrGlyph).width(Fill).into()
    }
}

impl Scratch {
    pub(super) fn variables_view(&self) -> View<'_> {
        let panel = &self.active.prompts;
        let doc = self.active.draft.base();
        let query = panel.variable_filter.trim().to_lowercase();
        let names = panel
            .values
            .keys()
            .chain(doc.variables.keys())
            .chain(panel.call_vars.keys())
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let mut body = column![].spacing(12);
        if query.is_empty() {
            body = body.push(self.conversation_context());
        }
        let mut automatic = column![].spacing(9);
        let mut custom = column![].spacing(12);
        let mut filtered = 0;
        let mut manual_count = 0;
        for key in names {
            let origin = source(panel, key);
            let preset = doc.variables.get(key);
            let current = panel.values.get(key);
            let draft = panel.call_vars.get(key);
            let saved = panel.sources.get(key) == Some(&VariableSource::Conversation);
            let manual = preset.is_some() || saved || draft.is_some();
            if !matches_filter(panel, key, preset.is_some(), &query) {
                continue;
            }
            filtered += 1;
            let title = text(format!("{{{{{key}}}}}"))
                .size(15)
                .color(look::ACCENT)
                .wrapping(Wrapping::WordOrGlyph);
            if !manual {
                let checking = matches!(key, "idle" | "idle_sq") && panel.resolving();
                automatic = automatic.push(
                    row![
                        title.width(if self.compact() { 182 } else { 240 }),
                        hint(origin).width(112),
                        if checking {
                            hint("Checking…").width(Fill).into()
                        } else {
                            value(current.map_or("", String::as_str))
                        }
                    ]
                    .align_y(Center)
                    .spacing(12),
                );
                continue;
            }
            manual_count += 1;
            let mut item = column![title].spacing(8);
            if let Some(choices) = preset {
                let note = if current.is_some() {
                    "Preset   ·   overrides the value below"
                } else {
                    "Preset"
                };
                item = item.push(
                    row![
                        hint(note).width(Fill),
                        cmd("Edit selected", EditVar(false, key.to_owned())),
                        cmd("Remove", RemoveVar(false, key.to_owned())).style(look::danger)
                    ]
                    .align_y(Center)
                    .spacing(8),
                );
                for (i, option) in choices.values().iter().enumerate() {
                    let selected = choices.selected() == i;
                    item = item.push(
                        row![
                            if selected {
                                button(text("Selected").size(14)).style(look::selected)
                            } else {
                                cmd("Use", UseChoice(key.to_owned(), i))
                            },
                            value(option),
                            (choices.values().len() > 1).then(|| cmd(
                                "Remove choice",
                                DropChoice(key.to_owned(), i)
                            )
                            .style(look::danger))
                        ]
                        .align_y(Center)
                        .spacing(8),
                    );
                }
            }
            if let Some(applied) = current
                && (!saved || draft != current)
            {
                let status = if saved && draft.is_none() {
                    "Conversation · pending removal"
                } else if saved && draft != current {
                    "Saved conversation"
                } else {
                    origin
                };
                item = item.push(
                    row![hint(status).width(134), value(applied)]
                        .align_y(Center)
                        .spacing(8),
                );
            }
            if let Some(staged) = draft {
                let changed = !saved || draft != current;
                item = item.push(
                    row![
                        column![
                            hint(if changed {
                                "Conversation draft"
                            } else {
                                "Conversation"
                            }),
                            value(staged)
                        ]
                        .width(Fill)
                        .spacing(4),
                        cmd("Edit", EditVar(true, key.to_owned())),
                        cmd("Remove", RemoveVar(true, key.to_owned())).style(look::danger)
                    ]
                    .spacing(8)
                    .align_y(Center),
                );
            }
            custom = custom.push(section(item));
        }
        if filtered == 0 {
            body = body.push(hint("No variables match this name or source."));
        }
        if manual_count > 0 {
            body = body.push(custom);
        }
        if filtered > manual_count {
            body = body.push(section(
                column![
                    row![
                        heading("Automatic values"),
                        hint("Selected branch   ·   Updated each turn")
                    ]
                    .spacing(14)
                    .align_y(Center)
                    .wrap(),
                    automatic
                ]
                .spacing(12),
            ));
        }
        let picker = &panel.pickers[Catalog::Variables as usize];
        if query.is_empty() && (!picker.filter.is_empty() || !picker.rows.is_empty()) {
            let mut sources = row![].spacing(6);
            for (_, name, rev) in picker.visible(&panel.presets) {
                sources = sources.push(cmd(name, ImportVars(*rev)));
            }
            body = body.push(section(column![
                heading("Copy choices from another preset"),
                hint("Adds independent copies to this draft. Existing names are kept and duplicates receive a number."),
                (!picker.filter.is_empty() || picker.pages() > 1)
                    .then(|| picker.search(Catalog::Variables, "Find a source preset")),
                sources.wrap()
            ].spacing(10)));
        }
        let editing = match &panel.edit_var {
            Some((true, _)) => "Editing conversation",
            Some((false, _)) => "Editing preset",
            None => "Variable name",
        };
        let actions = row![
            cmd(
                if matches!(panel.edit_var, Some((true, _))) {
                    "Update conversation"
                } else {
                    "Set in conversation"
                },
                StoreVar(true)
            ),
            cmd(
                if matches!(panel.edit_var, Some((false, _))) {
                    "Update preset"
                } else {
                    "Set in preset"
                },
                StoreVar(false)
            ),
            doc.variables
                .contains_key(panel.var.trim())
                .then(|| cmd("Add choice", AddChoice)),
            (panel.edit_var.is_some() || !panel.var.is_empty() || !panel.value.is_empty())
                .then(|| cmd("Clear", ClearVariable))
        ]
        .align_y(Center)
        .spacing(6)
        .wrap();
        column![
            row![
                text_input("Find a name or source", &panel.variable_filter)
                    .on_input(|s| Input::Prompt(FilterValues(s))),
                cmd("Check references", CheckVariables),
                button("Save conversation settings")
                    .style(look::primary)
                    .on_press_maybe(panel.context_edited.then_some(Input::Prompt(SaveCall)))
            ]
            .align_y(Center)
            .spacing(8),
            list(body),
            column![
                row![
                    column![
                        hint(editing),
                        text_input("Name", &panel.var).on_input(|s| Input::Prompt(Variable(s)))
                    ]
                    .width(Fill)
                    .spacing(4),
                    column![
                        hint("Value"),
                        text_input("Value", &panel.value).on_input(|s| Input::Prompt(Value(s)))
                    ]
                    .width(Fill)
                    .spacing(4)
                ]
                .spacing(10),
                actions
            ]
            .spacing(8)
        ]
        .spacing(10)
        .height(Fill)
        .into()
    }

    fn conversation_context(&self) -> View<'_> {
        let p = &self.active.prompts;
        let edit = |label: &'static str, placeholder, entry: &str, make: fn(String) -> Control| {
            column![
                hint(label),
                text_input(placeholder, entry).on_input(move |s| Input::Prompt(make(s)))
            ]
            .width(Fill)
            .spacing(4)
        };
        section(column![
            row![
                heading("Conversation context"),
                hint("Preset values take priority when names match.")
            ].spacing(14).align_y(Center).wrap(),
            row![
                edit("Speaker", "Assistant name", &p.speaker, Speaker),
                edit("Custom tags", "Comma-separated tags", &p.tags, Tags),
                edit("Attachment expiry", "Visible user turns", &p.expiry, Expiry)
            ].spacing(12),
            hint("Expiry counts visible user turns. Use 0 to keep all. Set {{user}} to name future user messages.")
        ].spacing(8)).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Input::Prompt;

    #[test]
    fn variable_sources_distinguish_drafts_from_applied_context() -> Result<()> {
        let mut app = Scratch::new()?;
        app.handle(Input::Setup)?;
        app.handle(Prompt(Show(Tab::Variables)))?;
        let original = app.active.plan.revision;
        let p = &app.active.prompts;
        assert_eq!(source(p, "user"), "App default");
        assert_eq!(source(p, "idle"), "Branch timing");
        assert_eq!(source(p, "tts.muted"), "Speech");
        assert!(matches_filter(p, "time", false, "clock"));
        app.handle(Prompt(Variable("tts.muted".into())))?;
        assert!(app.handle(Prompt(StoreVar(true))).is_err());
        assert!(!app.active.prompts.context_edited);

        for action in [
            Variable("user".into()),
            Value("private draft".into()),
            StoreVar(true),
        ] {
            app.handle(Prompt(action))?;
        }
        let p = &app.active.prompts;
        assert!(matches_filter(p, "user", false, "conversation"));
        assert!(!matches_filter(p, "user", false, "private draft"));
        assert_eq!(source(p, "user"), "App default");
        assert_eq!(p.values["user"], "You");
        assert_eq!(p.call_vars["user"], "private draft");

        app.handle(Prompt(SaveCall))?;
        assert_eq!(app.active.plan.revision, original);
        assert_eq!(source(&app.active.prompts, "user"), "Conversation");
        app.handle(Prompt(EditVar(true, "user".into())))?;
        app.handle(Prompt(Variable("changed".into())))?;
        app.handle(Prompt(ClearVariable))?;
        let p = &app.active.prompts;
        assert!(p.edit_var.is_none() && p.var.is_empty() && p.value.is_empty());
        assert_eq!(p.call_vars["user"], "private draft");

        for action in [
            Variable("user".into()),
            Value("preset choice".into()),
            StoreVar(false),
            FilterValues("preset".into()),
        ] {
            app.handle(Prompt(action))?;
        }
        let p = &app.active.prompts;
        let doc = app.active.draft.base();
        assert!(matches_filter(
            p,
            "user",
            doc.variables.contains_key("user"),
            &p.variable_filter
        ));
        assert_eq!(p.values["user"], "private draft");
        assert_eq!(doc.variables["user"].values(), &["preset choice"]);
        app.handle(Prompt(RemoveVar(true, "user".into())))?;
        assert_eq!(source(&app.active.prompts, "user"), "Conversation");
        app.handle(Prompt(SaveCall))?;
        assert_eq!(source(&app.active.prompts, "user"), "App default");
        assert_eq!(app.active.prompts.values["user"], "You");
        assert_eq!(app.active.plan.revision, original);
        assert_eq!(
            app.active.draft.base().variables["user"].values(),
            &["preset choice"]
        );
        Ok(())
    }
}
