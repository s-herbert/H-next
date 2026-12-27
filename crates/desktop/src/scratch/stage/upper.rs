//! Reply actions always target the pair in view. The expanded transport
//! belongs to the *playing* reply, even while browsing other pairs.
use super::*;
use iced_widget::column;
use look::{RED, tooltip};

fn action<'a>(id: Icon, tip: impl Into<std::borrow::Cow<'a, str>>, input: Input) -> View<'a> {
    let color = match id {
        Icon::Delete => RED,
        Icon::View => ACCENT,
        _ => INK,
    };
    tooltip(
        button(glyph(id, 18., color))
            .padding(9)
            .style(look::ghost)
            .on_press(input),
        tip,
        false,
    )
}

fn chip(id: Icon, label: &'static str, input: Input) -> View<'static> {
    button(
        row![glyph(id, 16., ACCENT), text(label).font(STRONG).size(14)]
            .spacing(7)
            .align_y(Vertical::Center),
    )
    .style(look::selected)
    .padding([8, 11])
    .on_press(input)
    .into()
}

impl Scratch {
    fn playback_button(&self, id: Id) -> View<'_> {
        let queued = self.state.waiting.contains(&id) && self.state.replay != Some(id);
        if queued {
            return chip(Icon::Close, "Dequeue", Input::Replay);
        }
        let cached = self.active.card.cached;
        let voice = self.state.voice_enabled;
        let busy = self.state.busy();
        // A cached replay is allowed with TTS off, but never start speech
        // unexpectedly when the user requested a caption-only replay.
        let label = match (busy, voice) {
            (true, _) => "Queue",
            (_, true) if cached => "Play saved",
            (_, true) => "Listen",
            _ => "Captions",
        };
        let play = if cached && voice {
            Input::CachedReplay(id)
        } else {
            Input::Replay
        };
        let primary = chip(Icon::Play, label, play);
        let primary = if voice && !cached {
            tooltip(primary, "ElevenLabs · May use credits", false)
        } else {
            primary
        };
        if cached && !voice {
            row![
                primary,
                action(Icon::Volume, "Play saved audio", Input::CachedReplay(id))
            ]
            .spacing(3)
            .into()
        } else {
            primary
        }
    }

    fn reply_actions(&self) -> Option<View<'_>> {
        let id = self.shown()?;
        let hidden = self.active.card.hidden;
        let idle = !self.running();
        let playing = Some(id) == self.state.presenting()
            || (self.state.active.is_some() && self.state.reply == Some(id));
        if playing {
            return None;
        }
        let label = if self.active.card.label.is_empty() {
            "Reply details".into()
        } else {
            format!(
                "Reply details   ·   {}",
                look::short(&self.active.card.label, 76)
            )
        };
        let mut tools = row![action(Icon::Info, label, Input::Inspect)]
            .align_y(Vertical::Center)
            .spacing(2);
        if idle {
            tools = tools
                .push(action(Icon::Retry, "Generate an alternative", Input::Retry))
                .push(action(
                    Icon::Pen,
                    "Edit reply",
                    Input::Review(Action::Open(Target::Reply)),
                ))
                .push(if hidden {
                    action(
                        Icon::View,
                        "Restore to model context",
                        Input::ToggleHidden(id),
                    )
                } else {
                    action(
                        Icon::Hide,
                        "Hide from model context",
                        Input::ToggleHidden(id),
                    )
                })
                .push(action(
                    Icon::Delete,
                    "Delete reply…",
                    Input::DeleteReply(id),
                ));
        }
        tools = tools
            .push(Space::new().width(3))
            .push(self.playback_button(id));
        Some(opaque(container(tools).padding(4).style(look::glass)))
    }

    fn transport(&self) -> Option<View<'_>> {
        use sound::Control::{Mute, Subtitles};
        let s = &self.state;
        let playing = s.busy();
        let signal = self.signal_button();
        if !playing && !s.paused && !s.ongoing && !s.dialogue_held && signal.is_none() {
            return None;
        }
        let mut strip = row![
            button(
                row![
                    glyph(if s.paused { Icon::Play } else { Icon::Pause }, 17., ACCENT),
                    text(if s.paused { "Resume" } else { "Pause" })
                        .size(14)
                        .font(STRONG)
                ]
                .align_y(Vertical::Center)
                .spacing(7)
            )
            .style(look::selected)
            .on_press(Input::Pause)
        ]
        .spacing(4)
        .align_y(Vertical::Center);
        if s.dialogue_held {
            strip = strip.push(chip(Icon::Play, "Resume reply", Input::HoldDialogue));
        }
        if playing {
            strip = strip
                .push(
                    button(glyph(
                        if s.muted { Icon::Mute } else { Icon::Volume },
                        18.,
                        if s.muted { RED } else { INK },
                    ))
                    .padding(9)
                    .style(look::ghost)
                    .on_press(Input::Sound(Mute)),
                )
                .push(
                    button(glyph(
                        Icon::Captions,
                        18.,
                        if s.caption_hidden { MUTED } else { ACCENT },
                    ))
                    .padding(9)
                    .style(look::ghost)
                    .on_press(Input::Sound(Subtitles)),
                );
        }
        if s.active.is_some() {
            strip = strip.push(tooltip(
                button(
                    row![
                        glyph(Icon::Stop, 15., RED),
                        text("Stop turn").size(14).font(STRONG)
                    ]
                    .align_y(Vertical::Center)
                    .spacing(5),
                )
                .style(look::danger)
                .on_press(Input::Stop),
                "Cancels pending actions   ·   Esc",
                false,
            ));
        }
        if let Some(signal) = signal {
            strip = strip.push(signal);
        }
        if s.replay.is_some() || s.checking_voice {
            let more = s.waiting.iter().filter(|id| Some(**id) != s.replay).count();
            let label = if more > 0 {
                format!("Skip   ·   {more} next")
            } else if s.checking_voice {
                "End test".into()
            } else {
                "Stop playback".into()
            };
            strip = strip.push(button(text(label).size(14)).on_press(Input::Skip));
        } else if let Some(voice) = self.stop_voice_control() {
            strip = strip.push(voice);
        }
        Some(opaque(
            container(strip.wrap()).padding(4).style(look::glass),
        ))
    }

    fn search_box(&self) -> Option<View<'_>> {
        if !self.chrome.search {
            return None;
        }
        let ready = !self.running() && !self.active.query.trim().is_empty();
        let search = look::text_input("Find in this conversation", &self.active.query)
            .id("call-search")
            .on_input(Input::Query)
            .on_submit_maybe(ready.then_some(Input::Find(1)));
        let step = |icon, direction| {
            button(glyph(icon, 17., if ready { INK } else { MUTED }))
                .padding(8)
                .style(look::ghost)
                .on_press_maybe(ready.then_some(Input::Find(direction)))
        };
        let body = row![
            search,
            step(Icon::Up, -1),
            step(Icon::Down, 1),
            button(glyph(Icon::Close, 18., INK))
                .padding(9)
                .style(look::ghost)
                .on_press(Input::Search)
        ]
        .spacing(4)
        .align_y(Vertical::Center);
        Some(opaque(
            container(body)
                .padding(6)
                .max_width(480)
                .style(look::floating),
        ))
    }

    pub(super) fn extra_transport_room(&self) -> bool {
        // Keep both Stop buttons in one place when switching to captions.
        // A second row only becomes necessary for overlapping transports.
        self.compact()
            && (self.state.dialogue_held
                || (self.state.active.is_some()
                    && (self.state.plugin.busy
                        || self.state.plugin.audible
                        || self.state.replay.is_some())))
    }

    pub(super) fn upper(&self) -> View<'_> {
        let compact = self.compact();
        let title = look::short(&self.active.title, if compact { 18 } else { 30 });
        let menu = button(
            row![
                glyph(Icon::Menu, 19., self.stage_ink(ACCENT)),
                text(title)
                    .color(self.stage_ink(INK))
                    .size(15)
                    .font(STRONG)
                    .wrapping(iced_wgpu::core::text::Wrapping::None)
            ]
            .spacing(11)
            .align_y(Vertical::Center),
        )
        .padding([10, 9])
        .clip(true)
        .style(look::ghost)
        .on_press(Input::Section(Page::Files));
        let mut tools = row![].align_y(Vertical::Center).spacing(3);
        if self.shown().is_some()
            && (self.shown() == self.state.presenting()
                || (self.state.active.is_some() && self.shown() == self.state.reply))
        {
            tools = tools.push(action(Icon::Info, "Reply details", Input::Inspect));
        }
        if !self.active.deck.is_empty() || self.active.card.anchor.is_some() {
            tools = tools.push(action(
                Icon::Search,
                "Find in conversation   ·   Ctrl + F",
                Input::Search,
            ));
            if !self.running() {
                tools = tools.push(action(
                    Icon::Map,
                    "Explore branches   ·   Ctrl + M",
                    Input::Navigate(map::Action::Toggle),
                ));
            }
        }
        tools = tools.push(action(
            Icon::Prompt,
            "Prompts",
            Input::Section(Page::Setup(prompts::Tab::Stack)),
        ));
        tools = tools.push(action(Icon::Tune, "Settings", Input::Setup));
        let tools = opaque(container(tools).padding(3).style(look::glass));
        let reply = self.reply_actions();
        let playback = self.transport();
        // Keep the title and settings aligned at the edges, even when
        // replay expands. A different reply can still be queued from here.
        let (center, below) = if reply.is_none() && !self.extra_transport_room() {
            (playback, None)
        } else {
            (reply, playback)
        };
        let top = row![
            container(menu).width(Fill),
            center,
            container(tools).align_right(Fill)
        ]
        .spacing(10)
        .align_y(Vertical::Center);
        container(
            column![top, below, self.search_box()]
                .width(Fill)
                .align_x(Horizontal::Center)
                .spacing(8),
        )
        .padding(Padding {
            top: 16.,
            left: 18.,
            right: 18.,
            bottom: 0.,
        })
        .into()
    }
}
