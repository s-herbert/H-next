use super::*;
use iced_widget::{checkbox, column, slider};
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
            .spacing(8)),
            self.rows.is_empty().then(|| text("No matches"))
        ]
        .spacing(8)
        .into()
    }
}

fn cmd<'a>(label: impl Into<String>, action: Control) -> View<'a> {
    button(text(label.into()).size(15))
        .on_press(Input::Prompt(action))
        .into()
}
fn toggle(label: &str, on: bool, flag: Flag) -> View<'_> {
    checkbox(on)
        .label(label)
        .on_toggle(move |on| Input::Prompt(Control::Toggle(flag, on)))
        .into()
}
fn field(label: &'static str, value: &str, f: Field) -> View<'static> {
    row![
        text(label).width(165),
        text_input(label, value).on_input(move |s| Input::Prompt(Control::Set(f, s)))
    ]
    .spacing(10)
    .into()
}
fn count(label: &'static str, n: usize, f: Field) -> View<'static> {
    let v = n.min(128) as u32;
    row![
        text(label).width(165),
        slider(0..=128, v, move |n| Input::Prompt(Control::Set(
            f,
            n.to_string()
        ))),
        text(n.to_string()).width(50)
    ]
    .spacing(10)
    .into()
}
fn title(b: &Block) -> String {
    let prefix = match b.kind {
        Kind::History { .. } => "History",
        Kind::Group => "Group",
        Kind::CharacterMarker => "Character",
        Kind::Instruction { role, .. } => {
            if b.options.character {
                "Character"
            } else {
                role.label()
            }
        }
    };
    format!(
        "{}{}{}  ·  {}",
        if b.enabled { "" } else { "Off  " },
        if b.group.is_some() { "↳ " } else { "" },
        prefix,
        b.name.chars().take(46).collect::<String>()
    )
}
impl Scratch {
    pub(crate) fn setup_view(&self) -> View<'_> {
        let v = &self.active;
        let tab = v.prompts.tab;
        let mut tabs = row![].spacing(8);
        for (id, label) in [
            (Tab::Model, "Model"),
            (Tab::Prompts, "Prompts"),
            (Tab::Rules, "Rules"),
            (Tab::Variables, "Variables"),
            (Tab::Presets, "Presets"),
            (Tab::Tools, "Tools"),
            (Tab::Preview, "Inspect"),
            (Tab::TextRules, "Text rules"),
        ] {
            tabs = tabs.push(
                button(label)
                    .on_press_maybe((id != tab).then_some(Input::Prompt(Control::Show(id)))),
            );
        }
        tabs = tabs.push(button("Find").on_press(Input::Settings(settings::Control::Toggle)));
        let body: View = match tab {
            Tab::Model => self.models(),
            Tab::TextRules => self.prose_view(),
            Tab::Tools => self.tools_view(),
            Tab::Prompts => self.editor_view(),
            Tab::Rules => self.rules_view(),
            Tab::Variables => self.variables_view(),
            Tab::Presets => self.presets_view(),
            Tab::Preview => column![
                row![
                    button("Preview next send").on_press(Input::Preview),
                    cmd("Retry from this pair", Control::RetryPreview),
                    cmd("Compare with applied", Control::Compare),
                    cmd("Check variables", Control::CheckVariables)
                ]
                .spacing(10)
                .wrap(),
                self.report_page(),
            ]
            .spacing(10)
            .height(Fill)
            .into(),
        };
        let mut view = column![tabs.wrap(), body].spacing(12).height(Fill);
        if !matches!(tab, Tab::Model | Tab::TextRules) {
            view = view.push(
                row![
                    button("Undo").on_press(Input::Undo),
                    button("Redo").on_press(Input::Redo),
                    button("Older").on_press(Input::Revision(-1)),
                    button("Newer").on_press(Input::Revision(1)),
                    button("Preview").on_press(Input::Preview),
                    text(format!(
                        "Applied r{}{}",
                        v.plan.revision,
                        v.browsing
                            .map_or(String::new(), |n| format!("  ·  Draft r{n}"))
                    ))
                    .width(Fill),
                    button("Save preset").on_press(Input::Save)
                ]
                .spacing(8),
            );
        }
        view.into()
    }
    fn tools_view(&self) -> View<'_> {
        use Control::*;
        let doc = self.active.draft.base();
        let entries = &self.active.prompts.tools;
        let mut body=column![text("Available actions").size(22),
          text("Enable actions per preset. Edit names and descriptions for the model. Leave fields empty for defaults. Save preset changes for future turns. Blocking applies immediately to all presets, including pending model actions.")].spacing(12);
        for t in entries {
            let key = t.key();
            let prefs = doc.tools.get(&key).cloned().unwrap_or_default();
            let target = key.clone();
            let block = key.clone();
            body = body.push(
                row![
                    checkbox(prefs.enabled)
                        .label(key.clone())
                        .on_toggle(move |on| Input::Prompt(Allow(target.clone(), on))),
                    checkbox(self.active.prompts.blocked.contains(&key))
                        .label("Block in all presets")
                        .on_toggle(move |on| Input::Prompt(BlockTool(block.clone(), on))),
                ]
                .spacing(18)
                .wrap(),
            );
            let target = key.clone();
            body = body.push(
                row![
                    text("Model name").width(140),
                    text_input(&t.spec.name, &prefs.model_name)
                        .on_input(move |s| Input::Prompt(ToolName(target.clone(), s))),
                    cmd("Reset wording", ResetTool(key.clone())),
                ]
                .spacing(8),
            );
            let target = key.clone();
            body = body.push(
                text_input(&t.spec.description, &prefs.description)
                    .on_input(move |s| Input::Prompt(Describe(target.clone(), None, s))),
            );
            for (field, f) in &t.spec.fields {
                let k = field.clone();
                let target = key.clone();
                let value = prefs.fields.get(field).map_or("", String::as_str);
                body =
                    body.push(row![
                        text(field).width(140),
                        text_input(&f.description, value).on_input(move |s| Input::Prompt(
                            Describe(target.clone(), Some(k.clone()), s)
                        ))
                    ]);
            }
        }
        for key in doc
            .tools
            .keys()
            .filter(|key| !entries.iter().any(|e| e.key() == **key))
        {
            body = body.push(
                row![
                    text(format!("{key}   ·   Unavailable here. Settings kept.")),
                    cmd("Reset wording", ResetTool(key.clone()))
                ]
                .spacing(8),
            );
        }
        scrollable(body.padding(8))
            .id("settings-panel")
            .height(Fill)
            .into()
    }
    fn editor_view(&self) -> View<'_> {
        use Control::*;
        let v = &self.active;
        let d = &v.draft;
        let m = &v.prompts;
        let needle = m.filter.trim().to_lowercase();
        let matching = || {
            d.base().blocks.iter().filter(|b| {
                needle.is_empty()
                    || b.name.to_lowercase().contains(&needle)
                    || title(b).to_lowercase().contains(&needle)
            })
        };
        let pages = if needle.is_empty() {
            d.base().blocks.len()
        } else {
            matching().count()
        }
        .div_ceil(PAGE);
        let page = m.page.min(pages.saturating_sub(1));
        let mut list = column![].spacing(5);
        for b in matching().skip(page * PAGE).take(PAGE) {
            let id = b.id;
            let label = title(b);
            list = list.push(
                row![
                    checkbox(m.marked_blocks.contains(&id))
                        .on_toggle(move |checked| Input::Prompt(Mark(id, checked)))
                        .size(16),
                    button(text(label).size(14))
                        .width(Fill)
                        .on_press_maybe((d.selected() != id).then_some(Input::Prompt(Select(id))))
                ]
                .align_y(iced_wgpu::core::Alignment::Center)
                .spacing(5),
            );
        }
        let histories = d
            .base()
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, Kind::History { .. }))
            .count();
        let menu = column![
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
            .align_y(iced_wgpu::core::Alignment::Center)),
            scrollable(list).height(Fill),
            row![
                cmd(
                    "+ Prompt",
                    Add(Kind::Instruction {
                        role: h_call::store::Role::System,
                        text: String::new()
                    })
                ),
                cmd("+ Group", Add(Kind::Group))
            ]
            .spacing(5),
            row![
                button("History").on_press_maybe((histories == 0).then(|| Input::Prompt(Add(
                    Kind::History {
                        welcome: String::new()
                    }
                )))),
                cmd("Character", Add(Kind::CharacterMarker))
            ]
            .spacing(5)
        ]
        .height(Fill)
        .width(224)
        .spacing(8);
        let mut panel = column![].spacing(10).height(Fill);
        if let Some(b) = d.block() {
            if !m.marked_blocks.is_empty() {
                let eligible = !m.marked_blocks.contains(&b.id)
                    && b.group.is_none_or(|id| !m.marked_blocks.contains(&id));
                let place = |label: &'static str, where_to| {
                    button(text(label).size(14))
                        .on_press_maybe(eligible.then_some(Input::Prompt(Place(where_to))))
                };
                panel = panel.push(
                    row![
                        text(format!("Move {} here", m.marked_blocks.len())).size(14),
                        place("Before", BlockPlacement::Before),
                        place("After", BlockPlacement::After),
                        matches!(b.kind, Kind::Group)
                            .then(|| place("Into group", BlockPlacement::InGroup)),
                        cmd("Cancel", ClearMarks)
                    ]
                    .align_y(iced_wgpu::core::Alignment::Center)
                    .spacing(6)
                    .wrap(),
                );
            }
            let mut header = row![
                text_input("Block name", &b.name).on_input(|s| Input::Prompt(Set(Field::Name, s))),
                cmd("↑", Move(-1)),
                cmd("↓", Move(1)),
            ]
            .spacing(8);
            if matches!(b.kind, Kind::History { .. }) {
                if !b.unrestricted() {
                    header = header.push(cmd("Restore history", RestoreHistory));
                }
                if histories > 1 {
                    header = header.push(cmd("Remove duplicate", Delete));
                }
            } else {
                header = header
                    .push(toggle("On", b.enabled, Flag::Enabled))
                    .push(cmd("Remove", Delete));
            }
            panel = panel.push(header);
            if let Kind::Instruction { role, .. } = b.kind {
                let next = match role {
                    h_call::store::Role::System => h_call::store::Role::User,
                    h_call::store::Role::User => h_call::store::Role::Assistant,
                    h_call::store::Role::Assistant => h_call::store::Role::System,
                };
                panel = panel.push(
                    row![
                        cmd(role.label(), Role(next)),
                        toggle("Character", b.options.character, Flag::Character),
                        cmd("Copy", Duplicate),
                        cmd("Find", SearchBar(!m.search)),
                        cmd("Rules & variants", Show(Tab::Rules))
                    ]
                    .spacing(10)
                    .wrap(),
                );
                if let Some(index) = d.variant() {
                    let variant = &b.options.variants[index];
                    panel = panel.push(
                        row![
                            text(format!(
                                "Editing {}  ·  {}",
                                variant.provider, variant.model
                            ))
                            .width(Fill),
                            cmd("Default", Variant(None))
                        ]
                        .spacing(8),
                    );
                }
            }
            match &b.kind{
                Kind::Instruction{..}|Kind::History{..}=>{
                    let literal=matches!(b.kind,Kind::History{..});
                    if literal{panel=panel.push(text("Optional opening message. Variable references stay literal here. Set history limits in Rules."))}
                    if m.search {
                        panel=panel.push(row![
                            text_input("Find",&m.needle).id("prompt-find").on_input(|s|Input::Prompt(Needle(s))).on_submit(Input::Prompt(FindText(false))),
                            cmd("Prev",FindText(true)),cmd("Next",FindText(false)),
                            cmd("Close",SearchBar(false))
                        ].spacing(5)).push(row![
                            text_input("Replace with",&m.replacement).on_input(|s|Input::Prompt(Replacement(s))).on_submit(Input::Prompt(ReplaceText(false))),
                            cmd("Replace",ReplaceText(false)),cmd("All",ReplaceText(true))
                        ].spacing(5))
                    }
                    let names=if literal {std::collections::BTreeSet::new()} else {m.values.keys().chain(d.base().variables.keys()).map(String::as_str).collect()};
                    let mut insert=row![].spacing(4);
                    let first=d.prefix().and_then(|q|names.iter().find(|s|s.starts_with(q)).map(|s|s.to_string()));
                    panel=panel.push(text_editor(&d.content).id("prompt-editor").height(Fill).on_action(Input::Edit).key_binding(move |key|{
                        if matches!(key.status,text_editor::Status::Focused{..}) && matches!(key.key,iced_wgpu::core::keyboard::Key::Named(iced_wgpu::core::keyboard::key::Named::Tab)) && let Some(name)=&first{
                            return Some(text_editor::Binding::Custom(Input::Prompt(Complete(name.clone()))))
                        }
                        crate::editor::key(key,Input::Undo,Input::Redo)
                    }));
                    let prefix=d.prefix().unwrap_or_default();
                    for name in names.into_iter().filter(|s|s.starts_with(prefix)).take(5){
                        insert=insert.push(cmd(format!("{{{{{name}}}}}"),Complete(name.to_owned())));
                    }
                    let warn=if literal {String::new()}else{d.warning(|key|m.values.contains_key(key)||d.base().variables.contains_key(key))};
                    if !warn.is_empty(){panel=panel.push(text(warn.chars().take(124).collect::<String>()).size(14))}
                    panel=panel.push(insert.wrap());
                }
                Kind::Group=>panel=panel.push(text("Moving a group brings its members. Assign prompts under Rules or check rows and choose Into group. Turning it off disables its prompts. Removing it keeps them.")),
                Kind::CharacterMarker=>panel=panel.push(text("Use Presets to bring marked prompts here. Individual character prompts can be placed anywhere.")),
            }
        }
        row![menu, panel].spacing(16).height(Fill).into()
    }
    fn rules_view(&self) -> View<'_> {
        use Control::*;
        let d = &self.active.draft;
        let Some(b) = d.block() else {
            return text("Choose a block first.").into();
        };
        let mut body = column![text(title(b)).size(22)].spacing(14);
        if matches!(b.kind, Kind::Instruction { .. } | Kind::Group) {
            body = body.push(field("All required tags",&b.require.join(", "),Field::Require))
                .push(field("Excluded tags",&b.exclude.join(", "),Field::Exclude))
                .push(text("Separate tags with commas. Automatic tags include in-sidequest, video-playing, listening-playing and audio-playing.").size(14));
        }
        if matches!(b.kind, Kind::Instruction { .. } | Kind::History { .. }) {
            body = body.push(field("XML wrapper", &b.options.xml, Field::Xml));
        }
        if matches!(b.kind, Kind::History { .. }) {
            let limit = if b.options.limit == 0 {
                String::new()
            } else {
                b.options.limit.to_string()
            };
            body=body.push(field("Last messages",&limit,Field::Limit))
                .push(text("Blank keeps the full branch. Ranges count visible messages in the chosen window, starting at zero."))
                .push(field("Omit ranges",&b.options.hidden_ranges,Field::Ranges))
                .push(field("Continue",&b.options.continue_message,Field::Continue))
                .push(field("Change direction",&b.options.steering_message,Field::Steering))
                .push(text("Leave blank for “Please continue.” and “Please take this in a new direction.”").size(14));
        }
        if matches!(b.kind, Kind::Instruction { .. }) {
            let mut groups = row![
                button("Ungrouped").on_press_maybe(b.group.map(|_| Input::Prompt(Group(None))))
            ]
            .spacing(8);
            for p in &d.base().blocks {
                if matches!(p.kind, Kind::Group) {
                    groups = groups.push(button(text(&p.name)).on_press_maybe(
                        (b.group != Some(p.id)).then_some(Input::Prompt(Group(Some(p.id)))),
                    ));
                }
            }
            body = body.push(groups.wrap()).push(toggle(
                "Trigger by keywords",
                b.condition.is_some(),
                Flag::Conditional,
            ));
            if let Some(c) = &b.condition {
                body = body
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
                        .spacing(16),
                    );
            }
            body = body
                .push(container(text("Model variants").size(22)).id("variants"))
                .push(toggle(
                    "Default instruction stays local",
                    b.options.local_only,
                    Flag::Local,
                ))
                .push(
                    row![
                        cmd("Edit default", Variant(None)),
                        cmd("Add variant", NewVariant)
                    ]
                    .spacing(8),
                );
            for (i, opt) in b.options.variants.iter().enumerate() {
                body = body.push(cmd(
                    format!("{}   /   {}", opt.provider, opt.model),
                    Variant(Some(i)),
                ));
            }
            if let Some(i) = d.variant() {
                let v = &b.options.variants[i];
                body = body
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
                            cmd("Remove variant", DropVariant)
                        ]
                        .spacing(12),
                    );
            }
            body=body.push(text("If there is no exact match the default text is used. A local restriction still blocks a hosted request.").size(14));
        }
        scrollable(body.padding(8))
            .id("settings-panel")
            .height(Fill)
            .into()
    }
    fn variables_view(&self) -> View<'_> {
        use Control::*;
        let panel = &self.active.prompts;
        let mut body = column![
            text("Conversation").size(22),
            row![
                text("Speaker").width(180),
                text_input("Assistant name", &panel.speaker)
                    .on_input(|s| Input::Prompt(Speaker(s)))
            ],
            row![
                text("Custom tags").width(180),
                text_input("Comma-separated tags", &panel.tags)
                    .on_input(|s| Input::Prompt(Tags(s)))
            ],
            row![
                text("Attachment expiry").width(180),
                text_input("Visible user turns, 0 keeps all", &panel.expiry)
                    .on_input(|s| Input::Prompt(Expiry(s)))
            ],
            row![
                text("Custom variables").size(22).width(Fill),
                cmd("Check references", CheckVariables)
            ],
            row![
                text_input("Variable name", &panel.var).on_input(|s| Input::Prompt(Variable(s))),
                text_input("Value", &panel.value).on_input(|s| Input::Prompt(Value(s)))
            ]
            .spacing(10),
            row![
                cmd("Set on conversation", StoreVar(true)),
                cmd("Set on preset", StoreVar(false))
            ]
            .spacing(10),
        ]
        .spacing(12);
        let doc = self.active.draft.base();
        if doc.variables.contains_key(panel.var.trim()) {
            body = body.push(cmd("Add this value as another choice", AddChoice));
        }
        for (name, value) in &panel.call_vars {
            body = body.push(
                row![
                    text("Call").width(58),
                    text(format!("{name}   ·   {value}")).width(Fill),
                    cmd("Edit", EditVar(true, name.clone())),
                    cmd("Remove", RemoveVar(true, name.clone()))
                ]
                .spacing(10),
            );
        }
        for (name, v) in &doc.variables {
            let selected = v.selected();
            body = body.push(
                row![
                    text("Preset").width(58),
                    text(name).width(Fill),
                    cmd("Edit selected", EditVar(false, name.clone())),
                    cmd("Remove", RemoveVar(false, name.clone()))
                ]
                .spacing(10),
            );
            for (i, value) in v.values().iter().enumerate() {
                let mut option = row![
                    button(text(if i == selected { "Selected" } else { "Use" }).size(14))
                        .on_press_maybe(
                            (i != selected).then(|| Input::Prompt(UseChoice(name.clone(), i)))
                        ),
                    text(value).size(16).width(Fill)
                ]
                .spacing(10);
                if v.values().len() > 1 {
                    option = option.push(cmd("Remove choice", DropChoice(name.clone(), i)));
                }
                body = body.push(option);
            }
        }
        let picker = &panel.pickers[Catalog::Variables as usize];
        if !picker.filter.is_empty() || !picker.rows.is_empty() {
            let mut sources = row![text("Copy choices from")].spacing(10);
            if !picker.filter.is_empty() || picker.pages() > 1 {
                body = body.push(picker.search(Catalog::Variables, "Find a source preset"));
            }
            for (_, name, rev) in picker.visible(&panel.presets) {
                sources = sources.push(cmd(name, ImportVars(*rev)));
            }
            body = body.push(sources.wrap());
        }
        body=body.push(cmd("Apply conversation changes",SaveCall))
            .push(text("Preset variables take precedence. Save them with the preset. Set user on this conversation to change the name on future user messages.").size(14))
            .push(text("Resolved at the selected branch").size(20));
        if panel.resolving() {
            body = body.push(text("Checking branch timing…").size(14));
        }
        let mut values = panel.values.clone();
        values.extend(doc.selected_values());
        for (key, v) in &values {
            body = body.push(text(format!("{{{{{key}}}}}    {v}")).size(15));
        }
        scrollable(body.padding(8))
            .id("settings-panel")
            .height(Fill)
            .into()
    }
    fn presets_view(&self) -> View<'_> {
        use Control::*;
        let v = &self.active;
        let p = &v.prompts;
        let mut body = column![
            toggle(
                "Require local inference for this entire preset",
                v.draft.base().local_only,
                Flag::StackLocal
            ),
            text_input("Preset name", &p.preset_name).on_input(|s| Input::Prompt(Name(s))),
            row![
                cmd("Rename", Rename),
                cmd("Save copy", Copy(false)),
                cmd("New preset", Copy(true)),
                cmd(
                    if p.retire {
                        "Confirm retirement"
                    } else {
                        "Retire"
                    },
                    Retire(p.retire)
                )
            ]
            .spacing(10),
            text("Switch for the next turn").size(20),
        ]
        .spacing(12);
        let doc = v.draft.base();
        let marker = doc
            .blocks
            .iter()
            .any(|b| matches!(b.kind, Kind::CharacterMarker));
        let marked = doc.blocks.iter().filter(|b| b.options.character).count();
        if let Some(proposed) = &p.marked {
            body=body.push(text(&proposed.description))
                .push(text("Shared pins and group conditions travel with these prompts. The rest of this preset, the call name and history stay in place. Save this draft separately.").size(15))
                .push(row![cmd("Apply to draft",ApplyMarked),cmd("Cancel",CancelMarked)].spacing(12));
        } else if marker || marked > 0 {
            let note = doc
                .character_source
                .as_ref()
                .map_or(String::new(), |s| format!("  ·  from r{}", s.revision));
            body =
                body.push(text(format!("Character   ·   {marked} marked prompts{note}")).size(17));
            if marker {
                body = body.push(
                    row![
                        text_input("Earlier revision in this preset", &p.earlier)
                            .on_input(|s| Input::Prompt(CharacterRevision(s)))
                            .width(255),
                        cmd("Review earlier Character", ReviewEarlier),
                        (marked > 0).then(|| cmd("Remove set", ReviewMarked(None)))
                    ]
                    .spacing(10),
                );
            } else {
                body=body.push(text("Add a Character insertion point in Prompts to swap just these instructions.").size(14));
            }
        }
        let picker = &p.pickers[Catalog::Presets as usize];
        body = body.push(picker.search(Catalog::Presets, "Find a preset"));
        for (preset, name, rev) in picker.visible(&p.presets) {
            let note = if v.plan.revision == *rev {
                "Applied"
            } else if v.preset == *preset {
                "Use latest"
            } else {
                "Use"
            };
            body = body.push(
                row![
                    button(text(format!("{note}   ·   {name}     r{rev}"))).on_press_maybe(
                        (*rev != v.plan.revision).then_some(Input::Prompt(Switch(*rev))),
                    ),
                    marker.then(|| cmd("Review Character", ReviewMarked(Some(*rev))))
                ]
                .spacing(10),
            );
            for ((_, base), _) in p
                .unsaved
                .range((*preset, Id::MIN)..=(*preset, Id::MAX))
                .filter(|((_, old), _)| old != rev)
            {
                body = body.push(cmd(
                    format!("Resume editor   ·   {name}   ·   based on r{base}"),
                    Switch(*base),
                ));
            }
        }
        body = body.push(container(text("Shared prompts").size(20)).id("shared"));
        if let Some(b) = v
            .draft
            .block()
            .filter(|b| matches!(b.kind, Kind::Instruction { .. }))
        {
            let pin = b.options.pin;
            let newer = p.updates.iter().any(|(id, _)| *id == b.id);
            body = body
                .push(text(format!(
                    "Selected   ·   {}   ·   {}",
                    b.name,
                    pin.map_or("Private".to_owned(), |n| format!("Pinned r{n}"))
                )))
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
                        newer.then(|| cmd("Adopt latest", Update(Some(b.id))))
                    ]
                    .spacing(8),
                );
        }
        if !p.updates.is_empty() {
            body = body.push(cmd(
                format!("Update all {} prompts and save", p.updates.len()),
                Update(None),
            ))
        }
        let picker = &p.pickers[Catalog::Shared as usize];
        if !picker.filter.is_empty() || picker.pages() > 1 {
            body = body.push(picker.search(Catalog::Shared, "Find a shared prompt"));
        }
        for (id, name) in picker.visible(&p.pins) {
            body = body.push(cmd(format!("Link {name}   ·   r{id}"), Link(*id)))
        }
        scrollable(body.padding(8))
            .id("settings-panel")
            .height(Fill)
            .into()
    }
}
