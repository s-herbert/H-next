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
    /// Only controls drawn directly on the stage need to adapt to a light
    /// custom background. Glass surfaces and the chosen ink stay as set.
    pub(super) fn stage_ink(&self, color: Color) -> Color {
        #[cfg(feature = "media")]
        if self.state.media.picture.is_some() {
            return color;
        }
        let background = self.style.background();
        if color.relative_contrast(background) >= 4.5 {
            color
        } else if Color::BLACK.relative_contrast(background) >= 4.5 {
            Color::BLACK
        } else {
            Color::WHITE
        }
    }

    pub(super) fn scene(&self) -> View<'_> {
        let drawer = self.editing();
        let visible_width = self.chrome.width() - self.drawer_width();
        let here = self.shown();
        let live = here.is_some() && here == self.state.presenting();
        let current = here.is_some() && self.state.active.is_some() && here == self.state.reply;
        let mut screen = h_stage::Scene {
            background: self.style.background(),
            ..Default::default()
        };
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
                let dots = glyph(Icon::More, 31., self.stage_ink(MUTED).scale_alpha(t));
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
            container(
                text("Waiting for replay to finish")
                    .size(18)
                    .color(self.stage_ink(MUTED)),
            )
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
        } else if self.workspace_page() == Some(Page::Setup(prompts::Tab::Style)) {
            self.style_sample()
        } else if self.active.card.anchor.is_some() {
            container(text("No reply yet").size(22).color(self.stage_ink(MUTED)))
                .center(Fill)
                .into()
        } else {
            self.empty_stage(drawer)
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

    fn empty_stage(&self, drawer: bool) -> View<'_> {
        // Model selection lives in its normal place below the composer.
        // The title menu owns conversation navigation, even on first run.
        let mark = glyph(
            Icon::Wave,
            if drawer { 36. } else { 46. },
            self.stage_ink(ACCENT),
        );
        let temporary = self.profile.is_none() && self.active.plan.route.provider != "unconfigured";
        let body = column![
            mark,
            (!drawer).then(|| text("H-next")
                .font(STRONG)
                .size(36)
                .color(self.stage_ink(INK))),
            (!drawer && temporary).then(|| text("Temporary profile   ·   Discarded on close")
                .size(14)
                .color(self.stage_ink(MUTED)))
        ]
        .spacing(14)
        .align_x(Horizontal::Center);
        container(body)
            .center(Fill)
            .padding(Padding {
                bottom: if drawer { 0. } else { 54. },
                ..Default::default()
            })
            .into()
    }
}
