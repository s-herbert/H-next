//! The preview follows the deck. The draft belongs to the conversation.
use super::*;
use iced_wgpu::core::{Length::Shrink, text::Wrapping};
use iced_widget::column;
use look::{DEEP, RED, WARN, tooltip};
use quick::Control as Quick;

fn action(id: Icon, label: &'static str, command: Input) -> View<'static> {
    tooltip(
        button(glyph(id, 19., INK))
            .padding(8)
            .style(look::ghost)
            .on_press(command),
        label,
        true,
    )
}

impl Scratch {
    fn attachments(&self) -> Option<View<'_>> {
        if self.staged_count() == 0 {
            return None;
        }
        let mut entries = row![].spacing(5);
        let attachment = |label: String, view: Option<Input>, remove: Input| {
            row![
                button(text(label).size(13))
                    .on_press_maybe(view)
                    .padding([5, 8]),
                tooltip(
                    button(glyph(Icon::Close, 15., INK))
                        .padding(6)
                        .on_press(remove),
                    "Remove attachment",
                    true
                ),
            ]
            .align_y(Vertical::Center)
            .spacing(2)
        };
        for (i, (mime, data)) in self.active.files.iter().enumerate() {
            entries = entries.push(attachment(
                format!(
                    "{}  ·  {} KB",
                    look::short(mime, 18),
                    data.len().div_ceil(1024)
                ),
                mime.starts_with("image/")
                    .then_some(Input::Files(files::Action::Picture(i))),
                Input::Files(files::Action::Remove(i)),
            ));
        }
        #[cfg(feature = "media")]
        if let Some((_, time, _)) = &self.media.attached {
            entries = entries.push(attachment(
                format!("Frame   {}", crate::player::format_time(*time)),
                Some(Input::Files(files::Action::Picture(
                    self.active.files.len(),
                ))),
                Input::Media(media::Control::Unshare),
            ));
        }
        Some(entries.wrap().into())
    }

    fn preview_line(&self, narrow: bool) -> Option<View<'_>> {
        let card = &self.active.card;
        let pair = self.active.deck.get(self.active.index);
        let can_edit = !self.running() && card.input(pair).is_some();
        let anchor = card.anchor.as_ref().map(|anchor| {
            let target = format!(
                "Sending after {}   ·   {}",
                anchor.role.label(),
                look::short(&anchor.preview, if narrow { 22 } else { 44 })
            );
            row![
                text(target).size(14).width(Fill).color(WARN),
                can_edit.then(
                    || button("Edit input").on_press(Input::Review(Action::Open(Target::User)))
                ),
                (pair.is_some() && !self.running())
                    .then(|| button("Use shown reply").on_press(Input::Page(0)))
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        });
        let Some(pair) = pair else {
            return anchor.map(View::from);
        };
        let label = if card.user.is_empty() {
            if pair.user.is_none() {
                "Continuation".to_owned()
            } else {
                "Attachment".to_owned()
            }
        } else {
            look::short(&card.user, if narrow { 53 } else { 80 })
        };
        let message = row![
            card.hidden
                .then(|| text("Hidden").font(STRONG).color(WARN).size(13)),
            pair.user
                .map(|_| text("You").font(STRONG).color(ACCENT).size(14)),
            text(label).size(14).color(MUTED).wrapping(Wrapping::None)
        ]
        .align_y(Vertical::Center)
        .spacing(8);
        // A search can land on an unanswered input next to a visible
        // pair. Preserve that pair's preview, but make it read-only until
        // “Use shown reply” puts the branch and its editor back in sync.
        if let Some(anchor) = anchor {
            Some(
                column![container(message).padding([3, 8]).clip(true), anchor]
                    .spacing(3)
                    .into(),
            )
        } else if can_edit {
            Some(tooltip(
                button(message)
                    .clip(true)
                    .padding([3, 8])
                    .style(look::ghost)
                    .on_press(Input::Review(Action::Open(Target::User))),
                "Edit the message that prompted this reply",
                true,
            ))
        } else {
            Some(container(message).padding([3, 8]).clip(true).into())
        }
    }

    fn draft_row(&self) -> View<'_> {
        let attach = action(
            Icon::Attach,
            "Attach a file",
            Input::Files(files::Action::Choose(crate::files::Kind::Attachment)),
        );
        let mic = self.state.dictation_enabled.then(|| {
            if self.mic.is_some() {
                tooltip(
                    button(glyph(Icon::Check, 19., ACCENT))
                        .padding(8)
                        .style(look::selected)
                        .on_press(Input::Dictate),
                    "Finish dictation",
                    true,
                )
            } else {
                action(Icon::Mic, "Dictate", Input::Dictate)
            }
        });
        let queued = self.queued();
        let active = self.state.active.is_some();
        let follow = if let Some(s) = self.state.series {
            tooltip(
                button(text(format!("End ×{}", s.remaining)).size(13))
                    .padding([7, 8])
                    .on_press(Input::Quick(Quick::Cancel)),
                "End the automatic series",
                true,
            )
        } else if queued {
            tooltip(
                button("Edit").padding([7, 9]).on_press(Input::Recall),
                "Recall queued message   ·   ↑",
                true,
            )
        } else if self.shown().is_some() && self.mic.is_none() && self.state.replay.is_none() {
            action(
                Icon::Continue,
                "Continue with one more reply",
                Input::Quick(Quick::Once),
            )
        } else {
            Space::new().into()
        };
        let (verb, hint) = if queued {
            ("Steer", "Interrupt with the queued message")
        } else if active {
            ("Queue", "Send after this turn   ·   Enter")
        } else {
            ("", "Send   ·   Enter    /    New line   ·   Shift + Enter")
        };
        let ready = self.mic.is_none()
            && (queued || !self.active.composer.content.is_empty() || self.staged_count() > 0);
        let send = tooltip(
            button(
                row![
                    (!verb.is_empty()).then(|| text(verb).size(14).font(STRONG)),
                    glyph(Icon::Send, 18., if ready { DEEP } else { MUTED })
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            )
            .style(look::primary)
            .padding(11)
            .on_press_maybe(ready.then_some(Input::Send)),
            hint,
            true,
        );
        // Keep siblings stable as dictation, attachments, and queue state
        // change. Recreating the editor's widget loses focus and IME state.
        row![
            row![attach, mic].align_y(Vertical::Center),
            self.message_editor(),
            follow,
            send
        ]
        .align_y(Vertical::Center)
        .spacing(6)
        .into()
    }

    fn composer_bar(&self, narrow: bool) -> View<'_> {
        // Keep optional tool replay surfaces independent of the draft row.
        let queued = self.queued().then(|| {
            // A second Enter goes to the live turn even after changing the
            // next model. Show that destination before any extra hints.
            let target = &self.state.steer_target;
            let next = &self.active.plan.route;
            let line = row![
                text("Queued").size(13).font(STRONG).color(ACCENT),
                text(format!(
                    "Enter steers {}",
                    look::short(target, if narrow { 42 } else { 67 })
                ))
                .size(14)
                .color(INK)
                .width(Fill)
            ]
            .spacing(10)
            .align_y(Vertical::Center);
            tooltip(
                line,
                format!(
                    "Wait to send to {} / {}. Press Enter to interrupt and send to {target}.",
                    next.provider, next.model
                ),
                true,
            )
        });
        let dictating = self.mic.as_ref().map(|_| {
            row![
                glyph(Icon::Mic, 16., RED),
                text(self.dictated.label).size(14).color(RED),
                text(look::short(&self.dictated.words, 60))
                    .size(14)
                    .width(Fill),
                button("Cancel").on_press(Input::CancelMic),
            ]
            .align_y(Vertical::Center)
            .spacing(8)
        });
        let above = column![
            self.preview_line(narrow),
            queued,
            dictating,
            self.attachments(),
            self.completions()
        ]
        .spacing(5);
        opaque(
            container(column![container(above).padding([0, 3]), self.draft_row()].spacing(1))
                .padding([9, 11])
                .width(Fill)
                .style(look::glass),
        )
    }

    fn pager(&self) -> Option<View<'_>> {
        let total = self.active.deck.len();
        if total == 0 {
            return None;
        }
        let index = self.active.index;
        let card = &self.active.card;
        let step = |id: Icon, dir: isize, enabled: bool, label| {
            tooltip(
                button(glyph(id, 16., if enabled { INK } else { look::DIM }))
                    .padding([5, 8])
                    .style(look::ghost)
                    .on_press_maybe(enabled.then_some(Input::Page(dir))),
                label,
                true,
            )
        };
        let alt = card.alternatives.len();
        Some(
            row![
                step(Icon::Up, -1, index > 0, "Previous reply   ·   ↑"),
                text(format!("{} / {total}", index + 1))
                    .font(STRONG)
                    .color(MUTED)
                    .size(13),
                step(Icon::Down, 1, index + 1 < total, "Next reply   ·   ↓"),
                (alt > 1).then(|| tooltip(
                    button(text(format!("Alt {} / {alt}", card.position + 1)).size(13))
                        .padding([4, 7])
                        .on_press_maybe((!self.running()).then_some(Input::Swipe(1))),
                    "Next alternative   ·   ←  →",
                    true
                ))
            ]
            .align_y(Vertical::Center)
            .spacing(1)
            .into(),
        )
    }

    fn lower_tools(&self, narrow: bool) -> View<'_> {
        let route = &self.active.plan.route;
        let next = if route.provider == "unconfigured" {
            "Choose model".to_owned()
        } else if route.provider == "script" {
            format!("Offline demo {}", route.model)
        } else {
            format!(
                "{}{}",
                look::short(
                    &connections::Panel::short_label(route),
                    if narrow { 17 } else { 30 }
                ),
                if self.text_only() { "   ·   Text" } else { "" }
            )
        };
        let next = if self.queued() {
            format!("Next   ·   {next}")
        } else {
            next
        };
        let setup_model = route.provider == "unconfigured" && !self.quick.open;
        let quick = tooltip(
            button(
                row![
                    glyph(
                        if self.quick.open {
                            Icon::Down
                        } else {
                            Icon::Up
                        },
                        14.,
                        ACCENT
                    ),
                    text(next).size(13).font(STRONG).wrapping(Wrapping::None)
                ]
                .align_y(Vertical::Center)
                .spacing(6),
            )
            .clip(true)
            .padding([5, 7])
            .style(look::ghost)
            .on_press(if setup_model {
                Input::Section(settings::Page::Setup(prompts::Tab::Model))
            } else {
                Input::Quick(Quick::Toggle)
            }),
            if setup_model {
                "Choose a provider and model"
            } else {
                "Quick settings   ·   Next model, voice, captions and continuations"
            },
            true,
        );
        let child = self.active.parent.is_some();
        let side = if !self.running() && (child || self.shown().is_some()) {
            let quest = action(
                Icon::Quest,
                if child {
                    "Sidequest context"
                } else {
                    "Start a sidequest"
                },
                Input::Review(Action::Open(Target::Entry)),
            );
            let quests = if child {
                row![
                    quest,
                    action(
                        Icon::Left,
                        "Pause sidequest and go back to parent",
                        Input::Review(Action::PauseQuest)
                    ),
                    tooltip(
                        button(text("Return").size(13))
                            .padding([5, 7])
                            .style(look::ghost)
                            .on_press(Input::Review(Action::Open(Target::Return))),
                        "Review return to parent",
                        true
                    )
                ]
                .align_y(Vertical::Center)
            } else if narrow {
                row![quest]
            } else {
                row![
                    button(
                        row![
                            glyph(Icon::Quest, 16., MUTED),
                            text("Sidequest").size(13).color(MUTED)
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .style(look::ghost)
                    .padding([5, 7])
                    .on_press(Input::Review(Action::Open(Target::Entry)))
                ]
            };
            Some(quests)
        } else {
            None
        };
        row![
            container(quick).width(Fill),
            self.pager(),
            container(row![side].align_y(Vertical::Center)).align_right(Fill)
        ]
        .align_y(Vertical::Center)
        .spacing(5)
        .height(34)
        .into()
    }

    pub(super) fn lower(&self, narrow: bool) -> View<'_> {
        let fallback = (!self.active.fallback.is_empty()).then(|| {
            text(look::short(&self.active.fallback, 112))
                .size(13)
                .color(WARN)
        });
        let extra = column![self.live_settings(), fallback]
            .align_x(Horizontal::Center)
            .spacing(6);
        #[cfg(feature = "media")]
        let extra = extra.push(self.video_controls());
        let controls = column![
            // At the ends of a panel scroll, never change the branch
            // underneath it. The inner scrollable gets first refusal.
            iced_widget::mouse_area(
                container(scrollable(extra).height(Shrink))
                    .max_height((self.chrome.height() * 0.46).max(164.))
            )
            .on_scroll(|_| Input::PanelScroll),
            self.composer_bar(narrow),
            self.lower_tools(narrow)
        ]
        .align_x(Horizontal::Center)
        .spacing(6);
        controls.into()
    }
}
