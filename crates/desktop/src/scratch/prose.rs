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
        let p = &self.prose;
        let field = |hint: &'static str, value: &str, set: fn(String) -> Control| {
            text_input(hint, value).on_input(move |s| Input::Prose(set(s)))
        };
        scrollable(iced_widget::column![
            text("Text rules for this profile").size(23),
            text("Leave the pattern empty to turn off a rule. Rules apply across presets and conversations.").size(15),
            text("On screen").size(18),
            text("Change reply text and revealed caption phrases. Saved messages, speech and audio timing stay intact. Very large display expansions show the original.").size(14),
            row![field("Pattern",&p.draft.display.pattern,DisplayPattern),field("Replacement",&p.draft.display.replacement,DisplayText)].spacing(8),
            iced_widget::checkbox(p.draft.show_directions).label("Show [voice directions] in settled replies").on_toggle(|v| Input::Prose(ShowDirections(v))),
            text("Sent to models").size(18),
            text("Rewrite prose in instructions, user input, history and summaries on future requests. Tool arguments including speak, results and private reasoning stay intact.").size(14),
            row![field("Pattern",&p.draft.send.pattern,SendPattern),field("Replacement",&p.draft.send.replacement,SendText)].spacing(8),
            text("Use Rust regex or /pattern/ims. Matching is global and Unicode. Use $1 and $<name> for captures, $& for the match and $$ for a dollar sign. Lookaround and pattern backreferences are unsupported.").size(14),
            row![field("Test both rules locally",&p.sample,Sample),button("Try").on_press(Input::Prose(Try))].spacing(8),
            row![button("Apply to profile").on_press(Input::Prose(Apply)),button("Undo changes").on_press(Input::Prose(Restore)),text(if p.saved==p.draft {"Saved"}else{"Unsaved"})].spacing(12),
            text(&p.result).size(15)
        ].spacing(12).padding(5)).height(Fill).into()
    }
}
