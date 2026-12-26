//! The reply is the only permanent layer. All controls float over a fixed
//! viewport, so revealing a menu never repositions words or resets a deck.
use super::*;
use chrome::{Edge, shelf};
use iced_wgpu::core::{
    Color, Padding,
    alignment::{Horizontal, Vertical},
};
use iced_widget::{Space, column, opaque, stack};
use look::{ACCENT, INK, Icon, MUTED, STRONG, button, glyph};
use settings::Page;
mod activity;
mod layout;
mod lower;
mod upper;
type View<'a> = Element<'a, Input, Theme, Renderer>;

impl Scratch {
    pub(super) fn scene(&self) -> View<'_> {
        let drawer = self.editing();
        let visible_width = self.chrome.width() - self.drawer_width();
        let here = self.shown();
        let live = here.is_some() && here == self.state.presenting();
        let current = here.is_some() && self.state.active.is_some() && here == self.state.reply;
        let mut screen = h_stage::Scene::default();
        #[cfg(feature = "media")]
        self.state.media.paint(&mut screen);
        if live && !self.state.caption_hidden {
            screen.size = self.size as f32;
            screen.reduced = self.reduced;
            screen.seconds = self.state.motion;
            screen.generation = self
                .state
                .active
                .filter(|_| self.state.replay.is_none())
                .map_or(self.state.voice_epoch, |(_, request)| request as u64);
            self.state
                .prepare_glyphs(&mut screen, self.prose.display.as_ref());
            if let Some(c) = &self.state.cue {
                let c = h_call::rewrite::caption(self.prose.display.as_ref(), c);
                screen.text = c.text.clone();
                screen.accent_from = c.accent_from;
                screen.onsets = c.onsets.clone();
                // Consecutive speak() calls can start with exactly the same word.
                let index = self.state.clip.map_or(0, |clip| clip.index as u64);
                screen.word = (index << 48) | c.at as u64;
                screen.progress = c.fraction;
                screen.duration = c.duration;
                screen.elapsed = c.elapsed;
                screen.past_end = c.past_end;
            }
            // No words have arrived yet. Do not invent a duration, show
            // private model output, or flash between two speech steps.
            let waiting = self.state.cue.is_none()
                && self.state.caption.is_empty()
                && (self.state.replay.is_some() || self.state.completed.is_empty());
            let view = if drawer {
                // Same sample and cue on the unobscured part of the stage.
                // Don't move the user's caption anchor while editing.
                screen.size = screen.size.min((visible_width / 6.).max(22.));
                screen.view()
            } else {
                self.placement.view(screen)
            };
            if waiting {
                let t = if self.reduced {
                    1.
                } else {
                    0.75 + 0.25 * (self.state.motion * 3.).sin()
                };
                let dots = glyph(Icon::More, 31., MUTED.scale_alpha(t));
                return stack![view, container(dots).center(Fill)].into();
            }
            return view;
        }
        #[cfg(feature = "media")]
        let video = self.state.media.picture.is_some();
        #[cfg(not(feature = "media"))]
        let video = false;
        #[cfg(feature = "media")]
        if video && (self.media.cinema || here.is_none() || live) {
            return screen.view();
        }
        let page: View = if current && !live {
            container(text("Waiting for replay to finish").size(18).color(MUTED))
                .center(Fill)
                .into()
        } else if let Some(id) = here {
            container(self.settled_page(id))
                .padding(if drawer {
                    Padding {
                        top: 78.,
                        bottom: 78.,
                        left: 10.,
                        right: 10.,
                    }
                } else {
                    Padding {
                        top: 94.,
                        bottom: 134.,
                        left: 56.,
                        right: 56.,
                    }
                })
                .width(Fill)
                .height(Fill)
                .into()
        } else if self.active.card.anchor.is_some() {
            container(text("No reply yet").size(22).color(MUTED))
                .center(Fill)
                .into()
        } else if drawer {
            // No setup links behind the drawer.
            container(
                column![
                    glyph(Icon::Wave, 36., ACCENT),
                    text(look::short(&self.active.title, 32))
                        .font(STRONG)
                        .size(22)
                        .align_x(Horizontal::Center),
                ]
                .align_x(Horizontal::Center)
                .spacing(14),
            )
            .center(Fill)
            .padding(16)
            .into()
        } else {
            self.begin()
        };
        let wash = if video {
            Color::BLACK.scale_alpha(0.54)
        } else {
            Color::TRANSPARENT
        };
        stack![
            screen.view(),
            container(page)
                .width(Fill)
                .height(Fill)
                .style(move |_| iced_widget::container::Style::default().background(wash))
        ]
        .into()
    }

    fn begin(&self) -> View<'_> {
        let connect = self.active.plan.route.provider == "unconfigured";
        let scratch = self.profile.is_none();
        let heading = if connect {
            "H-next"
        } else {
            self.active.title.as_str()
        };
        let message = if connect {
            "Choose a model for this conversation."
        } else if scratch {
            "Temporary conversation   ·   Discarded on close"
        } else {
            "Send the first message when you’re ready."
        };
        let mut body = column![
            glyph(Icon::Wave, 46., ACCENT),
            text(look::short(heading, 46))
                .font(STRONG)
                .size(36)
                .align_x(Horizontal::Center),
            text(message).size(16).color(MUTED)
        ]
        .spacing(13)
        .align_x(Horizontal::Center);
        if connect {
            body = body.push(Space::new().height(4)).push(
                row![
                    button("Set up model")
                        .style(look::primary)
                        .padding([11, 20])
                        .on_press(Input::Section(Page::Setup(prompts::Tab::Model))),
                    button("Conversations")
                        .padding([11, 20])
                        .on_press(Input::Section(Page::Files))
                ]
                .spacing(12),
            );
        }
        container(body)
            .center(Fill)
            .padding(Padding {
                bottom: 54.,
                ..Default::default()
            })
            .into()
    }
}
