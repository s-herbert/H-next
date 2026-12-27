//! Profile-local appearance for the stage and completed replies. The renderer reads the
//! live palette directly, without editing a conversation or a prompt.
use super::*;
use iced_wgpu::core::{Alignment::Center, Border, Color};
use iced_widget::{Space, button, column, slider};
use std::time::{Duration, Instant};

mod ink;
pub(super) use ink::Ink;
pub(super) const KEY: &str = "reply_colors";
type Rgb = [u8; 3];
type View<'a> = Element<'a, Input, Theme, Renderer>;

const BLUE: Rgb = [117, 204, 255];
const PINK: Rgb = [255, 165, 211];
const BACKGROUNDS: [Rgb; 8] = [
    [0, 0, 0],
    [34, 38, 46],
    [19, 35, 65],
    [42, 29, 62],
    [60, 27, 45],
    [55, 38, 29],
    [19, 50, 41],
    [13, 47, 59],
];
const SWATCHES: [Rgb; 8] = [
    [239, 244, 255],
    BLUE,
    [91, 184, 232],
    [177, 158, 255],
    PINK,
    [255, 166, 147],
    [255, 219, 149],
    [119, 233, 208],
];

// Keep the original reply_colors fields at the top level so existing
// profiles can load their chosen gradient and default to black.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Appearance {
    #[serde(flatten)]
    reply: Colors,
    #[serde(default)]
    background: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Colors {
    base: Rgb,
    accent: Rgb,
    balance: u8,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            base: BLUE,
            accent: PINK,
            balance: 36,
        }
    }
}

fn rgb([r, g, b]: Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}
fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}
fn parse(value: &str) -> Option<Rgb> {
    let value = value.trim();
    let code = value.strip_prefix('#').unwrap_or(value);
    if code.len() != 6 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(code, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

#[derive(Debug, Clone, Copy)]
pub enum Part {
    Base,
    Accent,
    Background,
}
#[derive(Debug, Clone)]
pub enum Control {
    Set(Part, String),
    Balance(u8),
    Release,
    Reset,
}

pub(super) struct Panel {
    pub(super) ink: Ink,
    base: String,
    accent: String,
    background: Rgb,
    background_hex: String,
    pub(super) save: Option<Instant>,
}

impl Panel {
    pub(super) fn new(appearance: Appearance) -> Self {
        let mut colors = appearance.reply;
        colors.balance = colors.balance.min(100);
        Self {
            ink: Ink::new(colors),
            base: hex(colors.base),
            accent: hex(colors.accent),
            background: appearance.background,
            background_hex: hex(appearance.background),
            save: None,
        }
    }
    fn appearance(&self) -> Appearance {
        Appearance {
            reply: self.ink.colors,
            background: self.background,
        }
    }
    pub(super) fn background(&self) -> Color {
        rgb(self.background)
    }
    pub(super) fn reset_fields(&mut self) {
        self.base = hex(self.ink.colors.base);
        self.accent = hex(self.ink.colors.accent);
        self.background_hex = hex(self.background);
    }
    fn picker(&self, part: Part) -> View<'_> {
        let (label, current, field) = match part {
            Part::Base => ("Base", self.ink.colors.base, &self.base),
            Part::Accent => ("Accent", self.ink.colors.accent, &self.accent),
            Part::Background => ("Background", self.background, &self.background_hex),
        };
        let dot = move |color| {
            container(Space::new().width(24).height(24)).style(move |_| {
                container::Style::default()
                    .background(rgb(color))
                    .border(look::edge(12., 0.14))
            })
        };
        let swatches = match part {
            Part::Background => BACKGROUNDS,
            Part::Base | Part::Accent => SWATCHES,
        };
        let choices = swatches.into_iter().map(move |color| {
            button(dot(color))
                .padding(4)
                .style(move |_, status| button::Style {
                    border: Border {
                        radius: 16.into(),
                        color: if color == current {
                            match part {
                                Part::Background => look::INK,
                                _ => rgb(color),
                            }
                        } else if status == button::Status::Hovered {
                            look::MUTED
                        } else {
                            Color::TRANSPARENT
                        },
                        width: 2.,
                    },
                    ..Default::default()
                })
                .on_press(Input::Style(Control::Set(part, hex(color))))
                .into()
        });
        let code = look::text_input("#RRGGBB", field)
            .on_input(move |value| Input::Style(Control::Set(part, value)))
            .size(15)
            .width(107)
            .padding([6, 10]);
        column![
            row![
                text(label).size(16).width(Fill),
                parse(field)
                    .is_none()
                    .then(|| text("#RRGGBB").size(13).color(look::WARN)),
                dot(current),
                code,
            ]
            .spacing(10)
            .align_y(Center),
            iced_widget::Row::with_children(choices).spacing(9),
        ]
        .spacing(9)
        .into()
    }
}

impl Scratch {
    pub(super) fn change_style(&mut self, change: Control) -> Result<()> {
        if self.workspace_page() != Some(settings::Page::Setup(prompts::Tab::Style)) {
            return Ok(());
        }
        let panel = &mut self.style;
        let mut next = panel.appearance();
        let drag = matches!(change, Control::Balance(_));
        let reset = matches!(change, Control::Reset);
        match change {
            Control::Set(part, value) => {
                let (field, color) = match part {
                    Part::Base => (&mut panel.base, &mut next.reply.base),
                    Part::Accent => (&mut panel.accent, &mut next.reply.accent),
                    Part::Background => (&mut panel.background_hex, &mut next.background),
                };
                // Allow partial hex edits. A pasted string can't change the
                // last good color until the entire value is valid.
                *field = value.trim().chars().take(8).collect();
                let Some(parsed) = parse(field) else {
                    return Ok(());
                };
                *color = parsed;
            }
            Control::Balance(v) => next.reply.balance = v.min(100),
            Control::Release => (),
            Control::Reset => next = Appearance::default(),
        }
        if next != panel.appearance() {
            if next.reply != panel.ink.colors {
                panel.ink = Ink::new(next.reply);
            }
            panel.background = next.background;
            // A drag paints immediately. Persist once on release, with a
            // short fallback for keyboard input or a lost pointer release.
            panel.save = Some(Instant::now() + Duration::from_millis(350));
        }
        if reset {
            panel.reset_fields();
        }
        if !drag {
            self.save_style()?;
        }
        Ok(())
    }

    pub(super) fn save_style(&mut self) -> Result<()> {
        if self.style.save.is_some() {
            let colors = self.style.appearance();
            self.style.save = Some(Instant::now() + Duration::from_secs(2));
            self.db.run(move |h| h.db.prefer(KEY, &colors))?;
            self.style.save = None;
        }
        Ok(())
    }

    pub(super) fn style_view(&self) -> View<'_> {
        let panel = &self.style;
        let colors = panel.ink.colors;
        let reset = look::button("Reset")
            .style(look::ghost)
            .on_press(Input::Style(Control::Reset));
        let balance = slider(0..=100, colors.balance, |v| {
            Input::Style(Control::Balance(v))
        })
        .default(Colors::default().balance)
        .on_release(Input::Style(Control::Release))
        .style(move |theme, status| {
            let mut style = slider::default(theme, status).with_circular_handle(9.);
            let t = f32::from(colors.balance) / 100.;
            style.rail.backgrounds = (panel.ink.rail(0., t), panel.ink.rail(t, 1.));
            style.rail.width = 6.;
            style.handle.background = look::INK.into();
            style.handle.border_color = look::BASE;
            style.handle.border_width = 2.;
            style
        });
        let body = column![
            row![look::heading("Stage colors").width(Fill), reset].align_y(Center),
            panel.picker(Part::Base),
            panel.picker(Part::Accent),
            column![
                row![
                    text("Balance").width(Fill),
                    text(colors.balance).color(look::MUTED)
                ],
                balance,
            ]
            .spacing(12),
            panel.picker(Part::Background),
        ]
        .spacing(24)
        .padding([0, 2]);
        scrollable(body)
            .height(Fill)
            .width(Fill)
            .id("settings-panel")
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;
    use settings::Page;
    const STYLE: Page = Page::Setup(prompts::Tab::Style);

    #[test]
    fn colors_survive_restart_and_incomplete_edits_stay_local() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Profile::parse(dir.path(), std::iter::empty(), false)?;
        let legacy = Colors {
            balance: 27,
            ..Colors::default()
        };
        {
            let app = Scratch::profile(profile.clone())?;
            app.db.run(move |h| h.db.prefer(KEY, &legacy))?;
        }
        let expected = Colors {
            base: [0xab, 0xcd, 0xef],
            accent: [0xff, 0xc0, 0xcb],
            balance: 64,
        };
        {
            let mut app = Scratch::profile(profile.clone())?;
            assert_eq!(app.style.ink.colors, legacy);
            assert_eq!(app.style.background(), Color::BLACK);
            let revision = app.active.plan.revision;
            app.handle(Input::Compose("still here".into()))?;
            app.handle(Input::Section(STYLE))?;
            app.handle(Input::Style(Control::Set(Part::Base, " abcDef ".into())))?;
            app.handle(Input::Style(Control::Set(Part::Accent, "#FFC0CB".into())))?;
            app.handle(Input::Style(Control::Set(
                Part::Background,
                "#193253".into(),
            )))?;
            app.handle(Input::Style(Control::Set(Part::Background, "#bad".into())))?;
            assert_eq!(app.style.background, [0x19, 0x32, 0x53]);
            for invalid in ["#", "#CC", "#00éFF", "+FF000", "ff00ff5", "red"] {
                app.handle(Input::Style(Control::Set(Part::Base, invalid.into())))?;
                assert_eq!(app.style.ink.colors.base, expected.base);
            }
            app.handle(Input::ReturnToStage)?;
            app.handle(Input::Section(STYLE))?;
            assert_eq!(app.style.base, "#ABCDEF");
            assert_eq!(app.style.background_hex, "#193253");
            assert_eq!(app.active.plan.revision, revision);
            assert_eq!(app.composed(), "still here");
            app.handle(Input::Style(Control::Balance(64)))?;
            assert!(app.style.save.is_some());
            // Closing the app mid-drag must still flush the final value.
        }
        {
            let mut app = Scratch::profile(profile.clone())?;
            assert_eq!(app.style.ink.colors, expected);
            assert_eq!(app.style.background, [0x19, 0x32, 0x53]);
            app.handle(Input::Section(STYLE))?;
            app.handle(Input::Style(Control::Balance(10)))?;
            app.handle(Input::Style(Control::Release))?;
            assert!(app.style.save.is_none());
            assert_eq!(
                app.db
                    .run(|h| h.db.preference::<Appearance>(KEY))?
                    .unwrap()
                    .reply
                    .balance,
                10
            );
            app.handle(Input::Style(Control::Reset))?;
        }
        let app = Scratch::profile(profile)?;
        assert_eq!(app.style.appearance(), Appearance::default());
        Ok(())
    }
}
