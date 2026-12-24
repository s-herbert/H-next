//! A preview resolves today’s draft. Historical inspection always reads
//! the selected swipe’s saved model, prompts and usage.
use super::*;
use std::fmt::Write;

use super::query::Query;
use std::sync::{Arc, atomic::AtomicBool};

type Report = (Arc<str>, Option<String>);
pub(super) struct Pending {
    placeholder: Arc<str>,
    read: Query<Report>,
}

impl Scratch {
    pub(super) fn cancel_inspection(&mut self) {
        if let Some(job) = self.inspection.take()
            && Arc::ptr_eq(&job.placeholder, &self.active.preview)
        {
            self.active.preview = Default::default();
        }
    }
    pub(super) fn inspect(&mut self, assistant: Id) -> Result<()> {
        let db = self.db.run(|h| h.db.reader())?;
        self.prepare_report(
            "inspect-reply",
            format!("Reading reply {assistant}…").into(),
            move |cancel| {
                let saved = db.inspect_turn(assistant, cancel)?;
                Ok((report(saved)?.into(), None))
            },
        )?;
        self.active.setup = true;
        Ok(())
    }
    pub(super) fn prepare_report(
        &mut self,
        worker: &'static str,
        placeholder: Arc<str>,
        read: impl FnOnce(Arc<AtomicBool>) -> Result<Report> + Send + 'static,
    ) -> Result<()> {
        let read = Query::start(worker, read)?;
        self.active.preview = placeholder.clone();
        self.inspection = Some(Pending { placeholder, read });
        self.active.prompts.cancel_context();
        self.active.prompts.tab = prompts::Tab::Preview;
        Ok(())
    }
    pub(super) fn poll_inspection(&mut self) {
        let Some(ref job) = self.inspection else {
            return;
        };
        // A newer inspection, preview, revision or call owns its own text.
        if !Arc::ptr_eq(&job.placeholder, &self.active.preview) {
            self.inspection = None;
            return;
        }
        self.active.preview = match job.read.poll() {
            Some(Ok((report, status))) => {
                if let Some(summary) = status {
                    self.active.status = summary;
                }
                report
            }
            Some(Err(e)) => {
                self.active.status = "Could not prepare report".into();
                e.to_string().into()
            }
            None => return,
        };
        self.inspection = None;
    }
}

pub(super) fn report(saved: Option<Inspection>) -> Result<String> {
    let Some(Inspection {
        attempts: steps,
        preset,
        selected,
        effects,
        offered,
    }) = saved
    else {
        return Ok("No generation record for this message. Its model, prompt selection and usage are unknown.".to_owned());
    };
    let first = steps.first().ok_or(Error::Invalid("Empty inspection"))?;
    let plan = &first.plan;
    let mut out = format!(
        "{}   ·   {}   ·   Preset revision {}\nRequested {} / {}   ·   {} {:?}\n",
        plan.display,
        if plan.speaker.is_empty() {
            "Unknown speaker ID"
        } else {
            &plan.speaker
        },
        plan.revision,
        plan.route.provider,
        plan.route.model,
        plan.route.protocol,
        plan.route.transport
    );
    if let Some(origin) = &preset.character_source {
        let _ = writeln!(
            out,
            "Character source   ·   Preset {} revision {}",
            origin.preset, origin.revision
        );
    }
    out.push_str("\nDelivery by request\nAudio estimates use unmuted samples with measured timing. A displayed word alone gives no evidence of speech.\n");
    let mut effects = effects.iter().peekable();
    for step in &steps {
        let _ = writeln!(
            out,
            "\nRequest {}   ·   {}   ·   reported {} / {}",
            step.request,
            step.state,
            step.provider.as_deref().unwrap_or("unknown"),
            step.model.as_deref().unwrap_or("unknown")
        );
        if let Some(input) = &step.steer {
            let _ = writeln!(out, "Steer   {input}");
        }
        let cost = match step.charge {
            Some(h_call::generation::Charge::Reported { value }) => {
                format!("provider reported {value}")
            }
            Some(h_call::generation::Charge::CalculatedUsd { value, .. }) => {
                format!("estimated USD {value:.6}")
            }
            None => "unknown".to_owned(),
        };
        let _ = writeln!(out, "Cost   {cost}");
        if let Some(usage) = &step.usage {
            let _ = writeln!(out, "Usage   {usage}");
        }
        if !step.generated.is_empty() {
            let _ = writeln!(out, "Received text\n{}", step.generated);
        }
        if let Some(progress) = &step.delivery {
            let failed = matches!(
                step.state.as_str(),
                "provider" | "invalid" | "timeout" | "transport" | "length" | "refused"
            );
            delivery(&mut out, progress, failed);
        }
        for (id, fragment) in &step.fragments {
            let _ = writeln!(
                out,
                "Unexecuted fragment {id}   ·   {}   ·   {}\n{}",
                fragment.name, fragment.id, fragment.arguments
            );
        }
        while let Some(effect) = effects.next_if(|e| e.request == step.request) {
            let _ = writeln!(
                out,
                "\nStep {}   ·   {}   ·   {}   ·   call {}",
                effect.id, effect.name, effect.state, effect.external_id
            );
            if effect.name == "speak"
                && let Some(line) = effect.arguments["text"].as_str()
            {
                let _ = writeln!(out, "Planned speech\n{line}");
            } else {
                let _ = writeln!(out, "Arguments   {}", effect.arguments);
            }
            if let Some(result) = &effect.result {
                let _ = writeln!(out, "Outcome   {result}");
            }
            if let Some(progress) = &effect.delivery {
                delivery(&mut out, progress, false);
            }
        }
        for (task, outcome) in &step.tasks {
            let _ = writeln!(out, "Background result   ·   {task}\n{outcome}\n");
        }
    }

    if let Some(selected) = selected {
        out.push_str("\nTemplates selected for this turn\nThese precede variable expansion and any send rule.\n");
        let mut blocks = preset.blocks.iter();
        for applied in selected {
            let b = blocks
                .find(|b| b.id == applied.block)
                .ok_or(Error::Invalid("Prompt missing from saved revision"))?;
            let pin = b
                .options
                .pin
                .map_or_else(String::new, |id| format!("   ·   Shared r{id}"));
            let marker = if b.options.character {
                "   ·   Character"
            } else {
                ""
            };
            let _ = write!(out, "\n{}{}{}   ·   ", b.name, marker, pin);
            if let Some(i) = applied.variant {
                let v = b
                    .options
                    .variants
                    .get(i)
                    .ok_or(Error::Invalid("Missing saved variant"))?;
                let _ = writeln!(out, "Variant {} / {}\n{}", v.provider, v.model, v.text);
            } else {
                match &b.kind {
                    Kind::History { welcome } => {
                        out.push_str("Selected history\n");
                        if !welcome.is_empty() {
                            let _ = writeln!(out, "Opening   {welcome}");
                        }
                    }
                    Kind::Instruction { role, text } => {
                        let kind = if b.options.variants.is_empty() {
                            "Base"
                        } else {
                            "Default fallback"
                        };
                        let _ = writeln!(out, "{kind}   ·   {}\n{text}", role.label());
                    }
                    _ => return Err(Error::Invalid("Invalid saved prompt selection")),
                }
            }
        }
    } else {
        out.push_str("\nPrompt selection was not recorded for this older turn.\n");
    }
    let _ = writeln!(
        out,
        "\nSettings\n{}\nOffered tools\n{}\n\nFull saved preset, including inactive prompts and alternatives\n{}",
        json(&first.generation)?,
        json(&offered)?,
        json(&preset)?
    );
    Ok(out)
}

fn json(value: &impl serde::Serialize) -> Result<String> {
    serde_json::to_string_pretty(value).map_err(|_| Error::Invalid("Unreadable generation record"))
}

fn delivery(out: &mut String, p: &Progress, failed: bool) {
    let state = if p.interrupted {
        "Interrupted"
    } else {
        "Displayed"
    };
    if let Some(index) = p
        .flushed_from
        .and_then(|from| p.displayed.is_char_boundary(from).then_some(from))
    {
        let (entered, flushed) = p.displayed.split_at(index);
        let cause = if failed { "request ended" } else { "Stop" };
        let _ = writeln!(out, "Before {cause}\n{entered}");
        if !flushed.is_empty() {
            let why = if failed {
                "when request ended"
            } else {
                "by Stop"
            };
            let _ = writeln!(out, "Revealed {why}\n{flushed}");
        }
    } else {
        let _ = writeln!(out, "{state}   ·   on stage\n{}", p.displayed);
    }
    if !p.voiced.is_empty() {
        out.push_str("Estimated complete words   ");
        let mut end = None;
        for r in &p.voiced {
            let Some(word) = p.displayed.get(r.clone()) else {
                continue;
            };
            if let Some(from) = end
                && let Some(gap) = p.displayed.get(from..r.start)
            {
                out.push_str(if gap.is_empty() {
                    ""
                } else if gap.trim().is_empty() {
                    " "
                } else {
                    " … "
                });
            }
            out.push_str(word);
            end = Some(r.end);
        }
        out.push('\n');
    }
    if let Some(word) = &p.partial_word {
        let _ = writeln!(out, "Estimated partial word   {word}");
    }
    if let Some(c) = p.speech_cut {
        let _ = writeln!(out, "Speech cut   {} ms since epoch", c.requested_ms);
        if let Some(end) = c.estimated_output_end_ms {
            let _ = writeln!(
                out,
                "Estimated output tail   {} ms",
                end.saturating_sub(c.requested_ms).max(0)
            );
        }
    }
}
