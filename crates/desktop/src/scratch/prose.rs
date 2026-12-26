//! Profile-wide, opt-in display and provider text substitutions.
use super::*;
use h_call::rewrite::{Compiled, Rules};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Control {
    ShowDirections(bool),
    DisplayPattern(String),
    DisplayText(String),
    SendPattern(String),
    SendText(String),
    Sample(String),
    Try,
    Apply,
    Restore,
}

pub(super) struct Panel {
    pub(super) display: Option<Compiled>,
    saved: Rules,
    draft: Rules,
    sample: String,
    result: String,
}

impl Panel {
    pub(super) fn new(db: &Host) -> Result<Self> {
        let saved = db.run(|h| Rules::load(&h.db))?;
        // An expression that no longer compiles can be repaired in Setup.
        // A broken send rule blocks future requests in Connection::current.
        let display = saved.display.compile().ok().flatten();
        Ok(Self {
            display,
            draft: saved.clone(),
            saved,
            sample: String::new(),
            result: String::new(),
        })
    }
    pub(super) fn project(
        &self,
        answer: &str,
        hits: &[std::ops::Range<usize>],
    ) -> (Arc<str>, Vec<std::ops::Range<usize>>) {
        let r = h_call::rewrite::reply(
            answer,
            self.display.as_ref(),
            self.saved.show_directions,
            hits,
        );
        (r.text.into(), r.hits)
    }
    pub(super) fn preview(&self) -> Result<Option<Compiled>> {
        self.saved.send.compile()
    }
}

pub(super) type Seen = (Option<Arc<str>>, Arc<str>);
impl Card {
    pub(super) fn deliver(&mut self, completed: Option<&Arc<str>>, caption: &Arc<str>) {
        let Some((prior, line)) = &self.seen else {
            return self.update_delivered(completed, caption);
        };
        if !Arc::ptr_eq(line, caption)
            || match (prior, completed) {
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            }
        {
            self.update_delivered(completed, caption)
        }
    }
    fn update_delivered(&mut self, completed: Option<&Arc<str>>, caption: &Arc<str>) {
        self.seen = Some((completed.cloned(), caption.clone()));
        self.projected.take();
        self.hits.clear();
        self.answer.clear();
        if let Some(s) = completed {
            self.answer.push_str(s);
        }
        if !self.answer.is_empty() && !caption.is_empty() {
            self.answer.push_str("\n\n");
        }
        self.answer.push_str(caption);
    }
}
impl Scratch {
    pub(super) fn displayed(&self) -> &str {
        self.projection()
    }
    pub(super) fn projection(&self) -> &Arc<str> {
        let card = &self.active.card;
        card.projected
            .get_or_init(|| self.prose.project(&card.answer, &[]).0)
    }

    pub(super) fn prose_control(&mut self, change: Control) -> Result<()> {
        use Control::*;
        let p = &mut self.prose;
        p.result.clear();
        match change {
            ShowDirections(v) => p.draft.show_directions = v,
            DisplayPattern(v) => p.draft.display.pattern = v,
            DisplayText(v) => p.draft.display.replacement = v,
            SendPattern(v) => p.draft.send.pattern = v,
            SendText(v) => p.draft.send.replacement = v,
            Sample(s) => p.sample = s,
            Restore => p.draft = p.saved.clone(),
            Try => {
                let check = |rule: &h_call::rewrite::Rule| -> Result<String> {
                    if let Some(c) = rule.compile()? {
                        Ok(c.apply(&p.sample)?.into_owned())
                    } else {
                        Ok(p.sample.clone())
                    }
                };
                p.result = format!(
                    "On screen    {}\nSent to model    {}",
                    h_call::rewrite::reply(
                        &check(&p.draft.display)?,
                        None,
                        p.draft.show_directions,
                        &[]
                    )
                    .text,
                    check(&p.draft.send)?
                );
            }
            Apply => {
                let display = p.draft.display.compile()?;
                let next = p.draft.clone();
                self.db.run(move |h| next.save(&mut h.db))?;
                p.saved = p.draft.clone();
                p.display = display;
                self.active.card.projected.take();
                self.remap_matches()?;
                self.active.preview = Default::default();
                self.active.status =
                    "Text rules saved. Outgoing changes start with the next turn.".into();
            }
        }
        Ok(())
    }
    pub(super) fn prose_view(&self) -> Element<'_, Input, Theme, Renderer> {
        use Control::*;
        use iced_wgpu::core::{Alignment::Center, text::Wrapping};
        use iced_widget::{checkbox, column};
        use look::{button, heading, hint, section, text_input};

        let p = &self.prose;
        let field = |label: &'static str, placeholder, value: &str, set: fn(String) -> Control| {
            column![
                hint(label),
                text_input(placeholder, value).on_input(move |s| Input::Prose(set(s)))
            ]
            .spacing(4)
            .width(Fill)
        };
        let rules = column![
            hint("These rules apply across all presets and conversations in this profile. Clear a pattern to turn off its rule."),
            section(column![
                heading("On screen"),
                hint("Change replies and revealed captions. Saved messages, speech and timing stay intact. Very large replacements fall back to the original text."),
                row![
                    field("Pattern", "Regular expression", &p.draft.display.pattern, DisplayPattern),
                    field("Replacement", "Text or captures", &p.draft.display.replacement, DisplayText)
                ].spacing(12),
                checkbox(p.draft.show_directions)
                    .label("Show [voice directions] in completed replies")
                    .on_toggle(|v| Input::Prose(ShowDirections(v)))
            ].spacing(10)),
            section(column![
                heading("Sent to models"),
                hint("Rewrite instructions, user input, history and summaries starting with the next turn. Tool arguments including speak(), results and private reasoning stay intact."),
                row![
                    field("Pattern", "Regular expression", &p.draft.send.pattern, SendPattern),
                    field("Replacement", "Text or captures", &p.draft.send.replacement, SendText)
                ].spacing(12)
            ].spacing(10)),
            section(column![
                heading("Try both rules locally"),
                row![
                    text_input("Sample text", &p.sample)
                        .on_input(|s| Input::Prose(Sample(s))).on_submit(Input::Prose(Try)),
                    button("Test rules").on_press(Input::Prose(Try))
                ].spacing(8).align_y(Center),
                (!p.result.is_empty()).then(|| text(&p.result).wrapping(Wrapping::WordOrGlyph).color(look::ACCENT)),
                hint("Use Rust regex or /pattern/ims. Matching is global and Unicode. Use $1 and $<name> for captures, $& for the match and $$ for a dollar sign. Lookaround and pattern backreferences are unsupported.")
            ].spacing(10))
        ].spacing(14);
        let changed = p.saved != p.draft;
        column![
            scrollable(rules)
                .id("settings-panel")
                .spacing(6)
                .height(Fill),
            row![
                text(if changed { "Unsaved changes" } else { "Saved" })
                    .width(Fill)
                    .size(14)
                    .color(if changed { look::WARN } else { look::MUTED }),
                button("Undo changes").on_press_maybe(changed.then_some(Input::Prose(Restore))),
                button("Apply to profile")
                    .style(look::primary)
                    .on_press(Input::Prose(Apply))
            ]
            .align_y(Center)
            .spacing(8)
        ]
        .spacing(12)
        .height(Fill)
        .into()
    }
}
