//! One place to load a conversation and change its setup. A page jump uses
//! the same entry/exit actions as a direct shortcut. Only the editor and
//! stage cache widget focus across visits, never a credential field.
use super::*;
use iced_wgpu::core::{Color, Length::Shrink, alignment::Vertical};
use iced_widget::{Space, column, mouse_area, opaque, stack};
use look::{ACCENT, INK, Icon, MUTED, STRONG, button, glyph};
use prompts::Tab;
use settings::Page;
type View<'a> = Element<'a, Input, Theme, Renderer>;

impl Page {
    fn label(self) -> (&'static str, Icon) {
        match self {
            Self::Files => ("Conversations", Icon::Book),
            Self::Setup(tab) => match tab {
                Tab::Model => ("Model", Icon::Model),
                Tab::Presets => ("Presets", Icon::Preset),
                Tab::Stack => ("Prompts", Icon::Prompt),
                Tab::Prompts => ("Editor", Icon::Prompt),
                Tab::Rules => ("Rules", Icon::Rules),
                Tab::Variables => ("Variables", Icon::Values),
                Tab::Tools => ("Tools", Icon::Tool),
                Tab::Preview => ("Inspect", Icon::View),
                Tab::TextRules => ("Text rules", Icon::Text),
                Tab::Style => ("Style", Icon::Palette),
            },
            Self::Voice => ("Voice", Icon::Wave),
            Self::Plugins => ("Plugins", Icon::Plug),
            #[cfg(feature = "media")]
            Self::Player => ("Player", Icon::Music),
        }
    }
}

impl Scratch {
    pub(super) fn workspace_page(&self) -> Option<Page> {
        if self.active.review.is_some() || self.map.is_some() || self.files.modal() {
            return None;
        }
        #[cfg(feature = "media")]
        if self.media.open {
            return Some(Page::Player);
        }
        if self.plugins.open {
            Some(Page::Plugins)
        } else if self.files.open {
            Some(Page::Files)
        } else if self.sound.open {
            Some(Page::Voice)
        } else if self.active.setup {
            Some(Page::Setup(self.active.prompts.tab))
        } else {
            None
        }
    }

    pub(super) fn dismiss_workspace(&mut self) -> Result<()> {
        if self.settings.take().is_some() {
            return Ok(());
        }
        if self.files.running() {
            self.files.cancel();
            return Ok(());
        }
        if self.files.open {
            return self.files(files::Action::Close);
        }
        if self.map.take().is_some() {
            return Ok(());
        }
        if self.active.review.is_some() {
            return self.review(Action::Cancel);
        }
        if self.plugins.open {
            self.plugin_control(plugins::Control::Close)?;
        }
        #[cfg(feature = "media")]
        if self.media.open {
            self.media_control(media::Control::Panel)?;
        }
        self.sound.open = false;
        if self.active.setup {
            self.close_setup();
            self.refresh_hints()?;
        }
        self.chrome.welcome();
        Ok(())
    }

    pub(super) fn open_page(&mut self, page: Page) -> Result<()> {
        if self.settings.is_some()
            || self.files.modal()
            || self.active.review.is_some()
            || self.map.is_some()
        {
            return Ok(());
        }
        let prior = self.workspace_page();
        if prior == Some(page) {
            return Ok(());
        }
        self.forget_find();
        self.cancel_mic();
        self.quick.open = false;
        self.quick.vars.clear();
        #[cfg(feature = "media")]
        self.close_playlist();
        if self.plugins.open {
            self.plugin_control(plugins::Control::Close)?;
        }
        if self.files.open {
            self.files(files::Action::Close)?;
        }
        #[cfg(feature = "media")]
        if self.media.open {
            self.media_control(media::Control::Panel)?;
        }
        self.sound.open = false;
        match page {
            Page::Setup(tab) => {
                if tab == Tab::Style {
                    self.style.reset_fields();
                }
                if !self.active.setup {
                    self.active.prompts.tab = tab;
                    self.handle(Input::Setup)?;
                } else if self.active.prompts.tab != tab {
                    self.prompt(prompts::Control::Show(tab))?;
                }
            }
            Page::Voice => {
                self.close_setup();
                self.sound(sound::Control::Open)?;
            }
            Page::Plugins => self.plugin_control(plugins::Control::Open)?,
            #[cfg(feature = "media")]
            Page::Player => self.media_control(media::Control::Panel)?,
            Page::Files => self.files(files::Action::Open)?,
        }
        Ok(())
    }

    /// Keep common adjustments beside the reply. Only dense tools like the
    /// full editor and advanced network settings need a wider surface.
    pub(super) fn drawer_width(&self) -> f32 {
        use Page::*;
        let w = self.chrome.width();
        match self.workspace_page() {
            #[cfg(feature = "media")]
            Some(Player) => (w * 0.43).clamp(544., 648.),
            Some(Setup(Tab::Style)) => (w * 0.38).clamp(458., 532.),
            Some(Setup(Tab::Stack)) => (w * 0.40).clamp(463., 568.),
            Some(Setup(Tab::Model)) if !self.connections.wide() => (w * 0.41).clamp(474., 576.),
            Some(Setup(Tab::Prompts)) if w < 1040. => 536.,
            Some(_) => (w * 0.55).clamp(718., 1050.).min(w - 232.),
            None => 0.,
        }
    }

    fn rail(&self, current: Page) -> View<'_> {
        use Page::*;
        let dense = self.chrome.height() < 734.;
        let choose = |page: Page| {
            let (name, icon) = page.label();
            let on =
                current == page || (page == Setup(Tab::Stack) && current == Setup(Tab::Prompts));
            let color = if on { ACCENT } else { MUTED };
            let caption = match page {
                Files => "Browse",
                _ => name,
            };
            let item = column![
                glyph(icon, if dense { 15. } else { 18. }, color),
                text(caption)
                    .size(if dense { 11.5 } else { 12. })
                    .color(color)
            ]
            .align_x(iced_wgpu::core::alignment::Horizontal::Center)
            .spacing(2);
            button(container(item).center_x(Fill))
                .padding([if dense { 3 } else { 7 }, 0])
                .style(if on { look::selected } else { look::ghost })
                .on_press(if current == page {
                    Input::ReturnToStage
                } else {
                    Input::Section(page)
                })
        };
        let gap = || Space::new().height(if dense { 3 } else { 10 });
        let mut pages = column![
            choose(Files),
            gap(),
            choose(Setup(Tab::Model)),
            choose(Setup(Tab::Stack)),
            choose(Setup(Tab::Presets)),
            choose(Setup(Tab::Rules)),
            choose(Setup(Tab::Variables)),
            choose(Setup(Tab::Tools)),
            choose(Setup(Tab::TextRules)),
            choose(Setup(Tab::Preview)),
            gap(),
            choose(Setup(Tab::Style)),
            choose(Voice)
        ]
        .spacing(1);
        #[cfg(feature = "media")]
        {
            if self.state.media.enabled.players() {
                pages = pages.push(choose(Player));
            }
        }
        pages = pages.push(choose(Plugins));
        let find = look::tooltip(
            button(container(glyph(Icon::Search, 18., MUTED)).center_x(Fill))
                .padding([7, 1])
                .style(look::ghost)
                .on_press(Input::Settings(settings::Control::Toggle)),
            "Find a setting   ·   Ctrl + K",
            false,
        );
        container(column![find, scrollable(pages).height(Fill)].spacing(if dense { 4 } else { 12 }))
            .padding([if dense { 5 } else { 12 }, 5])
            .width(82)
            .height(Fill)
            .style(|_| container::Style::default().background(Color::from_rgb8(17, 23, 30)))
            .into()
    }

    fn beside_drawer(&self) -> View<'_> {
        let room = self.chrome.width() - self.drawer_width();
        // The already visible reply and video stay live. The backdrop
        // consumes a click without passing it to the composer or deck.
        let dismiss = opaque(
            mouse_area(Space::new().width(Fill).height(Fill))
                .on_press(Input::ReturnToStage)
                .on_scroll(|_| Input::PanelScroll),
        );
        let title = button(
            row![
                glyph(Icon::Left, 18., self.stage_ink(ACCENT)),
                (room >= 198.).then(|| text(look::short(
                    &self.active.title,
                    ((room - 82.) / 8.).max(5.) as usize
                ))
                .font(STRONG)
                .size(15)
                .color(self.stage_ink(INK))
                .wrapping(iced_wgpu::core::text::Wrapping::None))
            ]
            .spacing(7)
            .align_y(Vertical::Center),
        )
        .on_press(Input::ReturnToStage)
        .style(look::ghost)
        .clip(true);
        let header = container(title).padding(14);
        let mut scene = stack![self.scene(), dismiss, header]
            .width(Fill)
            .height(Fill);
        if room > 240. && !self.active.card.user.is_empty() {
            let preview = text(look::short(
                &self.active.card.user,
                ((room - 60.) / 8.).max(5.) as usize,
            ))
            .size(14)
            .color(self.stage_ink(MUTED))
            .wrapping(iced_wgpu::core::text::Wrapping::None);
            scene = scene.push(
                container(preview)
                    .center_x(Fill)
                    .align_bottom(Fill)
                    .padding(28)
                    .clip(true),
            );
        }
        container(scene).width(Fill).height(Fill).clip(true).into()
    }

    pub(super) fn signal_button(&self) -> Option<View<'_>> {
        (self.state.plugin.busy || self.state.plugin.audible).then(|| {
            button(text("Stop signal").size(14))
                .style(look::danger)
                .on_press(Input::Plugin(plugins::Control::Off(
                    self.state.plugin.activation,
                )))
                .into()
        })
    }

    // Keep the transport at the same width for the rest of a voiced
    // turn. Re-centering the strip after a click can move Stop turn
    // under the pointer before the user releases a second click.
    pub(super) fn stop_voice_control(&self) -> Option<View<'_>> {
        let state = &self.state;
        if self.can_stop_voice() {
            Some(look::tooltip(
                button(text("Stop voice").size(14).center())
                    .width(91)
                    .on_press(Input::Sound(sound::Control::StopVoice)),
                "Captions continue",
                false,
            ))
        } else if state.active.is_some()
            && state.voice_enabled
            && state.replay.is_none()
            && !state.checking_voice
        {
            Some(
                text("Voice off")
                    .size(14)
                    .width(91)
                    .center()
                    .color(MUTED)
                    .into(),
            )
        } else {
            None
        }
    }
    pub(super) fn workspace_transport(&self) -> View<'_> {
        let state = &self.state;
        let pause = state.paused || state.ongoing || state.busy() || state.dialogue_held;
        row![
            self.signal_button(),
            pause.then(|| button(if state.paused {
                "Resume all"
            } else {
                "Pause all"
            })
            .on_press(Input::Pause)),
            // Keep Stop turn in place when Stop voice disappears.
            state.active.map(|_| button("Stop turn")
                .style(look::danger)
                .on_press(Input::Stop)),
            state
                .dialogue_held
                .then(|| button(text("Resume reply").size(14)).on_press(Input::HoldDialogue)),
            (state.replay.is_some() || state.checking_voice).then(|| button(
                text(if state.checking_voice {
                    "End test"
                } else if state.waiting.iter().any(|id| Some(*id) != state.replay) {
                    "Skip"
                } else {
                    "Stop replay"
                })
                .size(14)
            )
            .on_press(Input::Skip)),
            self.stop_voice_control(),
        ]
        .align_y(Vertical::Center)
        .spacing(7)
        .wrap()
        .into()
    }

    fn footer(&self) -> View<'_> {
        let status = self.panel_status();
        let msg = if status.is_empty() {
            if self.profile.is_none() {
                "Temporary profile   ·   Discarded on close"
            } else {
                ""
            }
        } else {
            status
        };
        container(
            scrollable(text(msg).size(13).color(if self.state.saving {
                look::WARN
            } else {
                MUTED
            }))
            .height(Shrink),
        )
        .max_height(58)
        .width(Fill)
        .into()
    }

    pub(super) fn workspace(&self) -> View<'_> {
        if let Some(search) = &self.settings {
            return container(search.view(self))
                .max_width(800)
                .max_height(580)
                .style(look::glass)
                .into_center();
        }
        let files = || self.files.view(self);
        let Some(page) = self.workspace_page() else {
            let content: View = if self.files.open || self.files.running() {
                files()
            } else if let Some(m) = &self.map {
                m.view()
            } else if let Some(r) = &self.active.review {
                r.view(
                    self.active.parent.is_some(),
                    (!matches!(
                        self.active.plan.route.provider.as_str(),
                        "script" | "unconfigured"
                    ))
                    .then_some(&self.active.plan.route.model),
                )
            } else {
                return self.stage();
            };
            return container(
                column![
                    content,
                    row![self.footer(), self.workspace_transport()]
                        .spacing(8)
                        .align_y(Vertical::Center)
                ]
                .spacing(16)
                .height(Fill),
            )
            .padding(if self.compact() { 16 } else { 28 })
            .max_width(1260)
            .max_height(1024)
            .style(look::glass)
            .into_center();
        };
        let body = match page {
            Page::Files => files(),
            Page::Voice => self
                .sound
                .view(!self.running(), self.size, self.reduced, &self.state),
            Page::Plugins => self.plugin_view(),
            #[cfg(feature = "media")]
            Page::Player => self.media_view(),
            Page::Setup(_) => self.setup_view(),
        };
        let width = self.drawer_width();
        let narrow = width < 600. || self.state.active.is_some() || self.state.dialogue_held;
        let space = if width < 576. {
            19.
        } else if self.compact() {
            13.
        } else {
            20.
        };
        let title = row![
            (page == Page::Setup(Tab::Prompts)).then(|| look::tooltip(
                button(glyph(Icon::Left, 18., ACCENT))
                    .padding(6)
                    .style(look::ghost)
                    .on_press(Input::Section(Page::Setup(Tab::Stack))),
                "Back to prompts",
                false
            )),
            text(page.label().0)
                .font(STRONG)
                .size(if self.compact() { 22 } else { 25 })
                .color(INK)
        ]
        .spacing(6)
        .align_y(Vertical::Center)
        .width(Fill);
        let back = button(glyph(Icon::Close, 19., INK))
            .padding(8)
            .style(look::ghost)
            .on_press(Input::ReturnToStage);
        let transport = self.state.busy()
            || self.state.paused
            || self.state.ongoing
            || self.state.dialogue_held
            || self.state.plugin.busy
            || self.state.plugin.audible;
        let head = row![
            title,
            (!narrow && transport).then(|| self.workspace_transport()),
            back
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        let main = container(
            column![
                head,
                (narrow && transport).then(|| self.workspace_transport()),
                body,
                self.footer()
            ]
            .height(Fill)
            .spacing(if self.chrome.height() < 630. {
                10.
            } else {
                space
            }),
        )
        .padding(space)
        .width(Fill)
        .height(Fill);
        let drawer = container(row![main, self.rail(page)].height(Fill))
            .width(width)
            .style(|_| {
                container::Style::default()
                    .background(look::BASE)
                    .shadow(iced_wgpu::core::Shadow {
                        color: Color::BLACK.scale_alpha(0.24),
                        blur_radius: 30.,
                        ..Default::default()
                    })
            });
        row![self.beside_drawer(), drawer].height(Fill).into()
    }
}

trait Center<'a> {
    fn into_center(self) -> View<'a>;
}
impl<'a> Center<'a> for iced_widget::Container<'a, Input, Theme, Renderer> {
    fn into_center(self) -> View<'a> {
        container(opaque(self))
            .center(Fill)
            .style(|_| container::Style::default().background(Color::from_rgb8(8, 11, 16)))
            .into()
    }
}
