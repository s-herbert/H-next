//! Compact conversation controls. Edit provider profiles in Model settings.
//! Selecting an already saved model never edits the active attempt.
use super::*;
use crate::host::Series;
use iced_widget::{pick_list, slider};

#[derive(Clone, Debug)]
pub enum Control {
    Toggle,
    Count(String),
    SetVariable(Id, String, usize),
    Continue(bool),
    Once,
    Redirect,
    Cancel,
}

#[derive(Default)]
pub(super) struct Quick {
    pub open: bool,
    pub(super) count: String,
    pub(super) vars: Vec<(String, VariableValue)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Choice(usize, String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl Scratch {
    pub(super) fn quick(&mut self, op: Control) -> Result<()> {
        use Control::*;
        let call = self.active.call;
        let turn = self.state.active.map(|v| v.0);
        let next = match op {
            Toggle => {
                if self.quick.open {
                    self.quick.vars.clear();
                } else {
                    let rev = self.active.plan.revision;
                    self.quick.vars = self.db.run(move |h| {
                        Ok(h.db
                            .inspect(rev)?
                            .variables
                            .into_iter()
                            .filter(|(_, v)| v.values().len() > 1)
                            .collect())
                    })?;
                }
                self.quick.open = !self.quick.open;
                return Ok(());
            }
            SetVariable(rev, name, index) => {
                let changed = Error::Invalid("The active preset changed. Reopen quick settings.");
                if !self.quick.open || rev != self.active.plan.revision {
                    return Err(changed);
                }
                let Some((_, original)) = self.quick.vars.iter_mut().find(|(k, _)| *k == name)
                else {
                    return Err(changed);
                };
                if original.selected() == index {
                    return Ok(());
                }
                let mut new = original.clone();
                new.select(index)?;
                let key = name.clone();
                let value = new.clone();
                // Base the new revision on what is in use. Do not publish a
                // different stack or the contents of an unsaved editor.
                self.active.plan = self.db.run(move |h| {
                    let setup =
                        h.db.setup(call)?
                            .filter(|s| !s.retired && s.plan.revision == rev)
                            .ok_or(changed)?;
                    let mut doc = h.db.inspect(rev)?;
                    doc.variables.insert(key, value);
                    h.db.revise_and_bind(call, setup.preset, &doc, &setup.plan)
                })?;
                let draft = &mut self.active.draft;
                if self.active.browsing.is_none()
                    && draft.base().variables.get(&name) == Some(original)
                {
                    let mut doc = draft.document();
                    doc.variables.insert(name.clone(), new.clone());
                    draft.open(doc, Some(draft.selected()), draft.variant());
                }
                *original = new;
                self.active.preview = Default::default();
                self.active.status = format!("Updated {name} for the next turn");
                return self.refresh_hints();
            }
            Count(s) => {
                self.quick.count = s;
                return Ok(());
            }
            Cancel => None,
            Once => {
                if self.mic.is_some()
                    || self.state.ticket.is_some()
                    || self.state.series.is_some()
                    || self.state.replay.is_some()
                {
                    return Err(Error::Invalid("Finish the pending reply first"));
                }
                Some(Series {
                    redirect: false,
                    remaining: 1,
                })
            }
            Continue(redirect) => {
                if self.mic.is_some() {
                    return Err(Error::Invalid("Finish dictating first"));
                }
                let s = self.quick.count.trim();
                let remaining = if s.is_empty() {
                    1
                } else {
                    s.parse()
                        .map_err(|_| Error::Invalid("Enter a whole reply count"))?
                };
                Some(Series {
                    redirect,
                    remaining,
                })
            }
            Redirect => self.state.series.map(|s| Series {
                redirect: !s.redirect,
                ..s
            }),
        };
        self.db.run(move |h| h.guidance(call, turn, next))?;
        self.quick.count.clear();
        self.poll()
    }
    pub(super) fn live_settings(&self) -> Option<Element<'_, Input, Theme, Renderer>> {
        if !self.quick.open {
            return None;
        }
        use Control::*;
        use Input::{Connection, Quick, Sound};
        use iced_wgpu::core::alignment::Vertical::Center;
        use iced_widget::column;
        use look::{ACCENT, Icon, MUTED, STRONG, button, glyph, text_input};
        use settings::Page;
        let choices = self
            .connections
            .list
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let r = &c.route;
                Choice(i, connections::Panel::short_label(r))
            })
            .collect::<Vec<_>>();
        let current = choices
            .iter()
            .find(|c| self.connections.list[c.0].route == self.active.plan.route)
            .cloned();
        let settings = Input::Section(Page::Setup(prompts::Tab::Model));
        let models: Element<'_, Input, Theme, Renderer> = if choices.is_empty() {
            button(text("Set up a model").size(14))
                .on_press(settings.clone())
                .into()
        } else {
            pick_list(choices, current, |choice| {
                Connection(connections::Control::Apply(choice.0))
            })
            .placeholder("Choose a model")
            .text_size(14)
            .width(Fill)
            .into()
        };
        let scripts = self.profile.is_none().then(|| {
            row![
                button("Demo A")
                    .padding([5, 8])
                    .on_press(Input::Script(false)),
                button("Demo B")
                    .padding([5, 8])
                    .on_press(Input::Script(true)),
            ]
            .spacing(4)
        });
        let close = look::tooltip(
            button(glyph(Icon::Close, 16., MUTED))
                .padding(7)
                .style(look::ghost)
                .on_press(Quick(Toggle)),
            "Close quick settings",
            true,
        );
        let next = row![
            look::heading("Next turn"),
            container(models).width(Fill),
            scripts,
            (!self.connections.list.is_empty())
                .then(|| button(text("Models").size(14)).on_press(settings)),
            button(text("Voice").size(14)).on_press(Input::Section(Page::Voice)),
            close,
        ]
        .align_y(Center)
        .spacing(8);
        let mix = self.sound.mix;
        let value = |name, reading: String| {
            row![
                text(name).size(13).width(Fill).color(MUTED),
                text(reading).size(13).font(STRONG).color(ACCENT)
            ]
            .align_y(Center)
        };
        let levels = row![
            column![
                value("Caption size", self.size.to_string()),
                slider(22..=160, self.size, Input::CaptionSize)
            ]
            .spacing(4)
            .width(Fill),
            column![
                value("Voice level", format!("{}%", mix.gain / 10)),
                slider(0..=1000, mix.gain as i32, |v| Sound(sound::Control::Level(
                    0, v
                )))
                .step(10)
            ]
            .spacing(4)
            .width(Fill),
            column![
                value("Speed", format!("{:.2}×", mix.tempo as f32 / 1000.)),
                slider(500..=2000, mix.tempo as i32, |v| Sound(
                    sound::Control::Level(2, v)
                ))
                .step(25)
            ]
            .spacing(4)
            .width(Fill),
        ]
        .align_y(Center)
        .spacing(21);
        let series = if let Some(s) = self.state.series {
            row![
                text(format!(
                    "{} left   ·   {}",
                    s.remaining,
                    if s.redirect {
                        "New direction"
                    } else {
                        "Continue"
                    }
                ))
                .size(14)
                .width(Fill),
                button(
                    text(if s.redirect {
                        "Undo change"
                    } else {
                        "Redirect once"
                    })
                    .size(14)
                )
                .on_press(Quick(Redirect)),
                button("Edit next").on_press(Input::Recall),
                button("End").style(look::danger).on_press(Quick(Cancel))
            ]
        } else {
            let ready = self.state.ticket.is_none()
                && self.mic.is_none()
                && self.state.replay.is_none()
                && !self.state.checking_voice;
            row![
                text("Replies").size(14),
                text_input("1", &self.quick.count)
                    .id("reply-count")
                    .on_input(|v| Quick(Count(v)))
                    .width(53)
                    .padding([6, 8]),
                button(text("Continue").size(14))
                    .on_press_maybe(ready.then_some(Quick(Continue(false)))),
                button(text("Redirect first").size(14))
                    .on_press_maybe(ready.then_some(Quick(Continue(true)))),
                text("Auto-sends. May use credits.").size(13).color(MUTED)
            ]
        };
        let compact = self.chrome.height() < 650.;
        let mut panel = column![next, levels].spacing(if compact { 8 } else { 12 });
        if !self.quick.vars.is_empty() {
            let rev = self.active.plan.revision;
            let mut options = row![].spacing(7);
            for (key, var) in &self.quick.vars {
                let list = var
                    .values()
                    .iter()
                    .enumerate()
                    .map(|(i, val)| Choice(i, format!("{key}  ·  {val}")))
                    .collect::<Vec<_>>();
                let current = list.get(var.selected()).cloned();
                options = options.push(
                    pick_list(list, current, move |c| {
                        Quick(SetVariable(rev, key.clone(), c.0))
                    })
                    .text_size(14)
                    .width(220),
                );
            }
            panel = panel.push(options.wrap());
        }
        let hold = (self.state.busy() || self.state.dialogue_held).then(|| {
            look::tooltip(
                button(
                    text(if self.state.dialogue_held {
                        "Resume reply"
                    } else {
                        "Hold reply"
                    })
                    .size(14),
                )
                .on_press(Input::HoldDialogue),
                "Hold speech and actions independently of other media",
                true,
            )
        });
        panel = panel.push(series.push(hold).spacing(8).align_y(Center).wrap());
        Some(iced_widget::opaque(
            container(panel)
                .padding([if compact { 9 } else { 13 }, 16])
                .width(Fill)
                .style(look::floating),
        ))
    }
}
