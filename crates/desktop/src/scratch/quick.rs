//! Compact call controls. Editing a model profile stays in Setup.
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
    Redirect,
    Cancel,
}

#[derive(Default)]
pub(super) struct Quick {
    pub open: bool,
    count: String,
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
                let changed =
                    Error::Invalid("The active preset changed. Reopen the call controls.");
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
        use look::{button, text_input};
        let choices = self
            .connections
            .list
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let r = &c.route;
                Choice(
                    i,
                    format!(
                        "{} · {} · {}",
                        r.provider,
                        r.model,
                        r.endpoint.host_str().unwrap_or("")
                    ),
                )
            })
            .collect::<Vec<_>>();
        let current = choices
            .iter()
            .find(|c| self.connections.list[c.0].route == self.active.plan.route)
            .cloned();
        let models: Element<'_, Input, Theme, Renderer> = if choices.is_empty() {
            button("Add model in Setup").on_press(Input::Setup).into()
        } else {
            pick_list(choices, current, |choice| {
                Connection(connections::Control::Apply(choice.0))
            })
            .placeholder("Next turn model")
            .text_size(14)
            .width(224)
            .into()
        };
        let mix = self.sound.mix;
        let controls = row![
            models,
            text(format!("CC  {}", self.size)).size(14),
            slider(22..=160, self.size, Input::CaptionSize),
            text(format!("Voice {}%", mix.gain / 10)).size(14),
            slider(0..=1000, mix.gain as i32, |v| Sound(sound::Control::Level(
                0, v
            )))
            .step(10),
            text(format!("{:.2}×", mix.tempo as f32 / 1000.)).size(14),
            slider(500..=2000, mix.tempo as i32, |v| Sound(
                sound::Control::Level(2, v)
            ))
            .step(25),
            button("Done").on_press(Quick(Toggle))
        ]
        .spacing(9)
        .align_y(iced_wgpu::core::alignment::Vertical::Center);
        let series = if let Some(s) = self.state.series {
            row![
                text(format!(
                    "{} left  ·  Next  {}",
                    s.remaining,
                    if s.redirect {
                        "Change direction"
                    } else {
                        "Continue"
                    }
                ))
                .size(15)
                .width(Fill),
                button(if s.redirect {
                    "Undo change"
                } else {
                    "Change direction once"
                })
                .on_press(Quick(Redirect)),
                button("Edit next").on_press(Input::Recall),
                button("End series").on_press(Quick(Cancel))
            ]
        } else {
            let ready =
                self.state.ticket.is_none() && self.mic.is_none() && self.state.replay.is_none();
            row![
                text("Replies").size(15),
                text_input("1", &self.quick.count)
                    .on_input(|v| Quick(Count(v)))
                    .width(60),
                button("Continue").on_press_maybe(ready.then_some(Quick(Continue(false)))),
                button("Change direction first")
                    .on_press_maybe(ready.then_some(Quick(Continue(true)))),
                text("Sends automatically. May use credits.")
                    .size(13)
                    .width(Fill)
            ]
        };
        let mut panel = iced_widget::column![
            controls,
            series
                .push(
                    button(if self.state.dialogue_held {
                        "Resume reply"
                    } else {
                        "Hold reply"
                    })
                    .on_press_maybe(
                        (self.state.busy() || self.state.dialogue_held)
                            .then_some(Input::HoldDialogue)
                    )
                )
                .spacing(9)
                .align_y(iced_wgpu::core::alignment::Vertical::Center)
        ]
        .spacing(7);
        if !self.quick.vars.is_empty() {
            let rev = self.active.plan.revision;
            let mut options = row![].spacing(8);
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
                    .width(205),
                );
            }
            panel = panel.push(
                container(
                    iced_widget::scrollable(options.wrap()).height(iced_wgpu::core::Length::Shrink),
                )
                .max_height(84),
            );
        }
        Some(panel.into())
    }
}
