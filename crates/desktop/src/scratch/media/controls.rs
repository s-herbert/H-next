//! Stage transport targets the visible source, independent of the tab last
//! edited in Player. The current track stays put while the playlist opens.
use super::*;
use iced_wgpu::core::{Alignment::Center, Color, alignment::Horizontal::Right, text::Wrapping};
use iced_widget::{container, opaque, row, slider, text};
use look::{Icon, button, icon};

pub(super) fn tip<'a>(content: impl Into<MediaElement<'a>>, label: &'a str) -> MediaElement<'a> {
    look::tooltip(content, label, true)
}
pub(super) fn action(glyph: Icon, label: &'static str, control: Control) -> MediaElement<'static> {
    tip(
        button(icon(glyph))
            .padding(5)
            .style(look::ghost)
            .on_press(Input::Media(control)),
        label,
    )
}
pub(super) fn track_style(theme: &Theme, status: slider::Status) -> slider::Style {
    let mut style = slider::default(theme, status);
    style.rail.width = 3.;
    style.rail.backgrounds = (
        look::ACCENT.into(),
        Color::from_rgba(0.84, 0.9, 1., 0.16).into(),
    );
    style.handle.background = look::INK.into();
    style.with_circular_handle(if status == slider::Status::Active {
        3.5
    } else {
        5.
    })
}
// Keep the seek target still when a digit comes or goes during the drag.
pub(super) fn time_width(duration: i64) -> u32 {
    if duration >= 100 * 3_600_000_000 {
        62
    } else if duration >= 3_600_000_000 {
        54
    } else {
        34
    }
}

impl Scratch {
    pub(super) fn media_play(&self, slot: usize) -> MediaElement<'static> {
        let (glyph, label, command) = if self.state.media.decks[slot].running {
            (Icon::Pause, "Pause this source", Command::Pause)
        } else {
            (Icon::Play, "Play this source", Command::Play)
        };
        tip(
            button(icon(glyph))
                .padding(5)
                .style(look::selected)
                .on_press(Input::Media(Control::At(slot, command))),
            label,
        )
    }
    pub(super) fn media_mute(&self, slot: usize) -> MediaElement<'static> {
        let muted = self.state.media.decks[slot].muted;
        let symbol = if muted {
            look::glyph(Icon::Mute, 18., look::WARN)
        } else {
            icon(Icon::Volume)
        };
        tip(
            button(symbol)
                .padding(5)
                .style(look::ghost)
                .on_press(Input::Media(Control::At(slot, Command::Mute(!muted)))),
            if muted { "Unmute" } else { "Mute" },
        )
    }
    pub(super) fn media_volume(&self, slot: usize) -> slider::Slider<'_, u32, Input, Theme> {
        slider(0..=1000, self.state.media.decks[slot].volume, move |v| {
            Input::Media(Control::At(slot, Command::Volume(v)))
        })
        .step(10u32)
        .style(track_style)
    }
    pub(super) fn media_loop(&self, slot: usize) -> MediaElement<'static> {
        let (mode, next) = match self.state.media.decks[slot].repeat {
            Repeat::Off => ("Off", Repeat::One),
            Repeat::One => ("One", Repeat::All),
            Repeat::All => ("All", Repeat::Off),
        };
        let mut toggle = button(
            row![icon(Icon::Loop), text(mode).size(13)]
                .spacing(6)
                .align_y(Center),
        )
        .padding([5, 8])
        .on_press(Input::Media(Control::At(slot, Command::Loop(next))));
        if self.state.media.decks[slot].repeat != Repeat::Off {
            toggle = toggle.style(look::selected);
        }
        tip(toggle, "Repeat one track, all tracks or none")
    }
    fn skip_seconds(&self, slot: usize, forward: bool) -> MediaElement<'static> {
        let delta = if forward { 10_000_000 } else { -10_000_000 };
        let target = self.state.media.decks[slot].position + delta;
        tip(
            button(
                text(if forward { "+10" } else { "−10" })
                    .size(13)
                    .width(28)
                    .center(),
            )
            .padding([5, 2])
            .style(look::ghost)
            .on_press(Input::Media(Control::At(
                slot,
                Command::Seek(target.max(0)),
            ))),
            if forward {
                "Forward 10 seconds"
            } else {
                "Back 10 seconds"
            },
        )
    }
    fn track_clock(&self, slot: usize) -> MediaElement<'static> {
        let pos = self.position(slot);
        let Some(end) = self.state.media.decks[slot].duration else {
            return text(format_time(pos)).size(12).color(look::MUTED).into();
        };
        let remaining = self.media.remaining[slot];
        let time = if remaining {
            format!("−{}", format_time(end - pos))
        } else {
            format_time(pos)
        };
        tip(
            button(
                text(time)
                    .size(12)
                    .width(time_width(end) + 7)
                    .align_x(Right)
                    .color(look::MUTED),
            )
            .padding([1, 4])
            .style(look::ghost)
            .on_press(Input::Media(Control::Remaining(slot))),
            if remaining {
                "Show elapsed time"
            } else {
                "Show time remaining"
            },
        )
    }
    pub(crate) fn listening_seek(&self) -> Option<MediaElement<'_>> {
        self.seek_bar(LISTENING, true)
    }
    pub(crate) fn video_controls(&self) -> Option<MediaElement<'_>> {
        let item = &self.state.media.decks[VIDEO];
        let name = item.labels.get(item.index)?;
        let at = |cmd| Control::At(VIDEO, cmd);
        let mut controls = row![
            action(
                Icon::Film,
                "Video settings and playlist",
                Control::OpenPlayer(VIDEO)
            ),
            self.media_play(VIDEO),
            action(Icon::Stop, "Stop video", at(Command::Stop)),
            self.skip_seconds(VIDEO, false),
            self.skip_seconds(VIDEO, true),
        ]
        .align_y(Center)
        .spacing(2);
        if item.labels.len() > 1 {
            controls = controls
                .push(action(Icon::Previous, "Previous video", at(Command::Prev)))
                .push(action(Icon::Next, "Next video", at(Command::Next)));
        }
        let center = if let Some(error) = item.error {
            tip(
                container(
                    text(error)
                        .size(13)
                        .color(look::WARN)
                        .wrapping(Wrapping::None),
                )
                .clip(true)
                .width(Fill),
                error,
            )
        } else if let Some(seek) = self.seek_bar(VIDEO, false) {
            seek
        } else {
            let label = if item.waiting {
                "Loading video…"
            } else {
                name
            };
            container(
                text(label)
                    .size(13)
                    .color(look::MUTED)
                    .wrapping(Wrapping::None),
            )
            .width(Fill)
            .clip(true)
            .into()
        };
        controls = controls
            .push(self.track_clock(VIDEO))
            .push(container(center).padding([0, 8]).width(Fill))
            .push(self.media_mute(VIDEO))
            .push(self.media_volume(VIDEO).width(62));
        if self.state.media.picture.is_some() {
            controls = controls.push(action(
                Icon::Fullscreen,
                if self.media.cinema {
                    "Show reply over video"
                } else {
                    "Show video only"
                },
                Control::Cinema,
            ));
        }
        Some(opaque(
            container(controls)
                .width(Fill)
                .padding([4, 9])
                .style(look::glass),
        ))
    }
}
