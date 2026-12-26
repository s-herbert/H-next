//! Each tab edits one source in the current conversation. Keep the video
//! visible while adjusting sync and separate attachments from model access.
use super::*;
use controls::{action, time_width, tip, track_style};
use iced_wgpu::core::{Alignment::Center, alignment::Horizontal::Right, text::Wrapping};
use iced_widget::{Space, column, container, row, scrollable, slider, text};
use look::{Icon, button, glyph, heading, hint, section};

fn apply(command: Command) -> Input {
    Input::Media(Control::Apply(command))
}

impl Scratch {
    pub(crate) fn media_view(&self) -> MediaElement<'_> {
        let p = &self.media;
        let mut tabs = row![].spacing(6);
        for (slot, name) in LABELS.iter().enumerate() {
            let item = &self.state.media.decks[slot];
            let selected = slot == p.slot;
            let (symbol, color) = if item.running && !self.state.paused {
                (Icon::Play, look::ACCENT)
            } else {
                (
                    match slot {
                        VIDEO => Icon::Film,
                        LISTENING => Icon::Music,
                        _ => Icon::Wave,
                    },
                    if selected { look::ACCENT } else { look::MUTED },
                )
            };
            let label = row![glyph(symbol, 15., color), text(*name).size(14)]
                .align_y(Center)
                .spacing(7);
            let mut tab = button(container(label).center_x(Fill))
                .width(Fill)
                .style(look::ghost)
                .padding([8, 3])
                .on_press_maybe(
                    (!selected && !p.working()).then_some(Input::Media(Control::Tab(slot))),
                );
            if selected {
                tab = tab.style(look::selected);
            }
            tabs = tabs.push(tab);
        }
        let empty = self.state.media.decks[p.slot].labels.is_empty();
        let body = if let Some(list) = &p.list {
            self.review_playlist(list)
        } else if empty {
            self.empty_player()
        } else {
            self.player_content()
        };
        column![tabs, body].height(Fill).spacing(14).into()
    }
    fn empty_player(&self) -> MediaElement<'_> {
        let (title, subtitle) = match self.media.slot {
            VIDEO => (
                "Watch a local video",
                "Drop a video or a local playlist here.",
            ),
            LISTENING => (
                "Listen together",
                "Drop music or a local playlist here. Playback controls appear next to the conversation.",
            ),
            _ => (
                "Add background audio",
                "Drop a local file or playlist here. Both ambient tracks can play alongside music and video.",
            ),
        };
        let content = column![
            heading(title),
            text(subtitle).color(look::MUTED),
            self.player_files(),
            hint("Playlists stay in this conversation. Prompt variables can share file names and playback details with the model.")
        ]
        .spacing(14);
        scrollable(content).spacing(6).height(Fill).into()
    }
    fn player_files(&self) -> MediaElement<'static> {
        if self.media.working() {
            return row![
                hint("Preparing selection…").width(Fill),
                button("Cancel").on_press(Input::Media(Control::Discard))
            ]
            .align_y(Center)
            .spacing(6)
            .into();
        }
        if self.state.media.decks[self.media.slot].labels.is_empty() {
            return button("Open file…")
                .style(look::primary)
                .on_press(Input::Media(Control::Choose(true)))
                .into();
        }
        row![
            button("Add…").on_press(Input::Media(Control::Choose(false))),
            tip(
                button("Replace…")
                    .style(look::ghost)
                    .on_press(Input::Media(Control::Choose(true))),
                "Open a file or playlist in place of this playlist"
            )
        ]
        .spacing(7)
        .into()
    }
    fn review_playlist(&self, list: &List) -> MediaElement<'static> {
        let mut files = column![].spacing(8);
        for path in &list.files {
            files = files.push(
                text(path.display().to_string())
                    .size(14)
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        let destination = LABELS[self.media.slot];
        let empty = self.state.media.decks[self.media.slot].labels.is_empty();
        let action = if list.replace && !empty {
            format!("Replace {destination} playlist")
        } else {
            format!("Add to {destination}")
        };
        let summary = format!(
            "{} local files · {} skipped",
            list.files.len(),
            list.ignored
        );
        let buttons = row![
            button(text(action))
                .style(look::primary)
                .on_press(Input::Media(Control::Load)),
            button("Cancel").on_press(Input::Media(Control::Discard))
        ]
        .spacing(8);
        let effect = if list.replace || empty {
            "Check these paths before loading. The first item will start playing."
        } else {
            "Check these paths before adding them. The current item will keep its place."
        };
        section(
            column![
                heading("Review playlist"),
                text(summary).color(look::MUTED),
                hint(effect),
                scrollable(files).height(Fill).spacing(8),
                buttons
            ]
            .height(Fill)
            .spacing(12),
        )
        .height(Fill)
        .into()
    }
    fn player_content(&self) -> MediaElement<'_> {
        // Leave the video playing beside the drawer. A single scroll
        // surface keeps the transport full width at the minimum window size.
        let mut body = column![self.playback_settings()].spacing(24);
        if self.media.slot == VIDEO {
            body = body
                .push(self.picture_settings())
                .push(self.frame_settings());
        }
        scrollable(body.push(self.playlist_settings()))
            .height(Fill)
            .spacing(9)
            .into()
    }
    fn playback_settings(&self) -> MediaElement<'_> {
        let slot = self.media.slot;
        let item = &self.state.media.decks[slot];
        let name = &item.labels[item.index];
        let status = if self.state.paused {
            "All paused"
        } else if item.waiting {
            "Buffering"
        } else if item.running {
            "Playing"
        } else if item.done {
            "Finished"
        } else {
            "Paused"
        };
        let header = row![
            heading(name).wrapping(Wrapping::WordOrGlyph).width(Fill),
            text(status).size(13).color(look::ACCENT)
        ]
        .spacing(8)
        .align_y(Center);
        let mut playback = column![header].spacing(10);
        if let Some(error) = item.error {
            playback = playback.push(text(error).size(14).color(look::WARN));
        }
        let duration = item.duration.map_or_else(|| "—".into(), format_time);
        let width = time_width(item.duration.unwrap_or_default());
        let track = self
            .seek_bar(slot, false)
            .unwrap_or_else(|| Space::new().width(Fill).into());
        playback = playback.push(
            row![
                text(format_time(self.position(slot)))
                    .size(13)
                    .width(width)
                    .color(look::MUTED),
                track,
                text(duration)
                    .size(13)
                    .width(width)
                    .align_x(Right)
                    .color(look::MUTED)
            ]
            .spacing(10)
            .align_y(Center),
        );
        let transport = row![
            action(Icon::Previous, "Previous", Control::Apply(Command::Prev)),
            self.media_play(slot),
            action(Icon::Next, "Next", Control::Apply(Command::Next)),
            action(Icon::Stop, "Stop and rewind", Control::Apply(Command::Stop)),
            self.media_loop(slot),
        ]
        .align_y(Center)
        .spacing(5);
        let level = row![
            self.media_mute(slot),
            self.media_volume(slot),
            text(format!("{}%", item.volume / 10)).size(14)
        ]
        .spacing(8)
        .align_y(Center);
        let peak = text(format!("Peak {}%", item.peak / 10))
            .size(13)
            .color(look::MUTED);
        let narrow = self.drawer_width() < 535.;
        let mut speeds = row![hint("Speed")].align_y(Center).spacing(4);
        for speed in [500, 750, 1000, 1250, 1500, 2000] {
            let mut choice = button(text(format!("{}×", speed as f32 / 1000.)).size(13))
                .padding([5, 7])
                .on_press_maybe((item.speed != speed).then_some(apply(Command::Speed(speed))));
            if speed == item.speed {
                choice = choice.style(look::selected);
            }
            speeds = speeds.push(choice);
        }
        if narrow {
            playback = playback.push(transport).push(level.push(peak));
        } else {
            playback = playback.push(row![transport, level].spacing(14).align_y(Center));
            speeds = speeds.push(container(peak).align_right(Fill));
        }
        playback.push(speeds.wrap()).into()
    }
    fn playlist_settings(&self) -> MediaElement<'_> {
        let item = &self.state.media.decks[self.media.slot];
        let n = item.labels.len();
        let header = row![
            heading("Playlist").width(Fill),
            text(format!("{} of {n}", item.index + 1))
                .size(13)
                .color(look::MUTED)
        ]
        .align_y(Center);
        let mut tools = row![self.player_files()].spacing(6).align_y(Center);
        if n > 1 {
            tools = tools
                .push(action(
                    Icon::Shuffle,
                    "Shuffle playlist",
                    Control::Apply(Command::Shuffle),
                ))
                .push(tip(
                    button(text("Keep current").size(13))
                        .style(look::ghost)
                        .on_press(apply(Command::Keep)),
                    "Remove every other entry from the playlist",
                ));
        }
        tools = tools.push(
            button(text("Clear").size(13))
                .style(look::danger)
                .on_press(apply(Command::Clear)),
        );
        let mut rows = column![header, tools.wrap()].spacing(7);
        for (i, name) in item.labels.iter().enumerate() {
            let title = button(
                row![
                    text((i + 1).to_string())
                        .size(13)
                        .width(30)
                        .color(look::MUTED),
                    text(name)
                        .color(if i == item.index {
                            look::ACCENT
                        } else {
                            look::INK
                        })
                        .width(Fill)
                        .size(14)
                        .wrapping(Wrapping::WordOrGlyph)
                ]
                .align_y(Center),
            )
            .width(Fill)
            .padding([7, 6])
            .style(look::ghost)
            .on_press(apply(Command::Choose(i)));
            let shift = |glyph, label, to: Option<usize>| {
                let color = if to.is_some() {
                    look::MUTED
                } else {
                    look::DIM.scale_alpha(0.4)
                };
                tip(
                    button(look::glyph(glyph, 17., color))
                        .padding(5)
                        .style(look::ghost)
                        .on_press_maybe(to.map(|j| apply(Command::Reorder(i, j)))),
                    label,
                )
            };
            rows = rows.push(
                row![
                    title,
                    shift(Icon::Up, "Move earlier", i.checked_sub(1)),
                    shift(Icon::Down, "Move later", (i + 1 < n).then_some(i + 1)),
                    action(
                        Icon::Close,
                        "Remove from playlist",
                        Control::Apply(Command::Remove(i))
                    )
                ]
                .align_y(Center)
                .spacing(2),
            );
        }
        rows.into()
    }
    fn picture_settings(&self) -> MediaElement<'static> {
        let m = &self.state.media;
        let (bar, offset) = self.offset_bar();
        let shift = |label: &'static str, value: i32| {
            let value = value.clamp(-20_000, 20_000);
            button(text(label).size(13))
                .padding([5, 8])
                .on_press_maybe((value != offset).then_some(apply(Command::Offset(value))))
        };
        let mut body = column![
            heading("Picture and sound"),
            row![
                hint("Sound offset   ·   Positive values delay audio").width(Fill),
                text(format!("{offset:+} ms")).size(13).color(look::ACCENT)
            ]
            .spacing(6)
            .align_y(Center),
            row![
                bar,
                shift("−50", offset - 50),
                shift("Reset", 0),
                shift("+50", offset + 50)
            ]
            .align_y(Center)
            .spacing(6),
            row![
                hint("Zoom").width(68),
                slider(50..=400, m.zoom, |v| apply(Command::Zoom(v))).style(track_style),
                text(format!("{}%", m.zoom)).size(13).width(40)
            ]
            .align_y(Center)
            .spacing(8)
        ]
        .spacing(10);
        for (index, label) in ["Pan X", "Pan Y"].into_iter().enumerate() {
            let pan = m.pan;
            body = body.push(
                row![
                    hint(label).width(68),
                    slider(-100..=100, pan[index], move |v| {
                        let mut next = pan;
                        next[index] = v;
                        apply(Command::Pan(next))
                    })
                    .style(track_style),
                    text(format!("{:+}", pan[index])).size(13).width(40)
                ]
                .align_y(Center)
                .spacing(8),
            );
        }
        body.into()
    }
    fn frame_settings(&self) -> MediaElement<'_> {
        let m = &self.state.media;
        if m.picture.is_none() {
            let message = if m.decks[VIDEO].waiting {
                "Loading video…"
            } else {
                "Play the video to preview and share a frame."
            };
            return column![heading("Video preview"), hint(message)]
                .spacing(8)
                .into();
        };
        // The drawer sits beside the playing scene. Keep a single stage
        // primitive per frame, including while a live caption is visible.
        let cinema = if self.media.cinema {
            "Show reply"
        } else {
            "Video only"
        };
        let focus = button(text(cinema).size(13))
            .padding([5, 9])
            .style(look::ghost)
            .on_press(Input::Media(Control::Cinema));
        let attachment = column![
            row![heading("Video frame").width(Fill), focus].align_y(Center),
            hint("Attach the current frame to your next message. Display time is estimated."),
            button("Attach frame").on_press_maybe(
                (!self.running() && !self.media.working())
                    .then_some(Input::Media(Control::Capture))
            )
        ]
        .spacing(8);
        let route = &self.active.plan.route;
        let model = m.grant.as_ref().unwrap_or(&route.model);
        let destination = format!(
            "{model}  ·  {}",
            route.endpoint.host_str().unwrap_or("local")
        );
        // Distinct widget trees drop a pending press when a grant expires.
        let access: MediaElement = if m.grant.is_some() {
            row![
                button("Revoke access")
                    .style(look::danger)
                    .on_press(Input::Media(Control::Revoke))
            ]
            .into()
        } else {
            button("Allow one frame")
                .on_press(Input::Media(Control::Grant))
                .into()
        };
        let permission = column![
            heading("Model access"),
            text(destination).size(14).color(look::ACCENT).wrapping(Wrapping::WordOrGlyph),
            hint("The model can pause this video to request one frame. Permission ends after five minutes, a seek or a change of video or model."),
            access
        ].spacing(8);
        column![attachment, permission].spacing(24).into()
    }
}
