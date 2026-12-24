//! Check the editable Preset without emitting prompt text or variable values
//! to logs. This is a reference check, independent of trigger evaluation.
use super::*;
use std::{collections::BTreeSet, fmt::Write};

const MAX_ISSUES: usize = 500;
fn short(s: &str) -> String {
    s.chars().take(120).collect()
}

pub(super) fn check(doc: &Preset, panel: &Panel) -> String {
    let mut report = String::from(
        "Variable references\nDraft prompts and applied conversation values. Includes disabled prompts and model variants.\n",
    );
    let mut used = BTreeSet::new();
    let mut count = 0;
    let mut scan = |field: &str, source: &str, literal: bool| {
        let mut seen = BTreeSet::new();
        for name in variable_names(source) {
            if !seen.insert(name) {
                continue;
            }
            let reason = if literal {
                "Opening text keeps braces literally"
            } else {
                if let Some((key, value)) = doc.variables.get_key_value(name) {
                    used.insert(key);
                    if value.values().get(value.selected()).is_some() {
                        continue;
                    }
                }
                if panel.values.contains_key(name) {
                    continue;
                }
                if panel.reserved.contains(name) {
                    "Unavailable in this context"
                } else {
                    "Unresolved"
                }
            };
            if count < MAX_ISSUES {
                let _ = writeln!(
                    report,
                    "{field}    ·    {reason}    {{{{{}}}}}",
                    short(name)
                );
            }
            count += 1;
        }
    };
    for b in &doc.blocks {
        let label = format!(
            "{}  {}{}",
            b.id,
            short(&b.name),
            if b.enabled { "" } else { " (off)" }
        );
        match &b.kind {
            Kind::Instruction { text, .. } => {
                scan(&label, text, false);
                for variant in &b.options.variants {
                    scan(
                        &format!(
                            "{label}  ·  {} / {}",
                            short(&variant.provider),
                            short(&variant.model)
                        ),
                        &variant.text,
                        false,
                    )
                }
            }
            Kind::History { welcome } => {
                scan(&format!("{label}  ·  Welcome"), welcome, true);
                scan(
                    &format!("{label}  ·  Continue"),
                    &b.options.continue_message,
                    false,
                );
                scan(
                    &format!("{label}  ·  Change direction"),
                    &b.options.steering_message,
                    false,
                );
            }
            Kind::CharacterMarker | Kind::Group => (),
        }
    }
    for name in doc.variables.keys().filter(|key| !used.contains(key)) {
        if count < MAX_ISSUES {
            let _ = writeln!(
                report,
                "No prompt references the preset variable “{}”",
                short(name)
            );
        }
        count += 1;
    }
    if count == 0 {
        report.push_str("All references resolve and every preset variable is used.");
    } else if count > MAX_ISSUES {
        let _ = writeln!(report, "Showing {MAX_ISSUES} of {count} findings.");
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn examines_disabled_blocks_variants_and_directions_without_resolving_welcome() -> Result<()> {
        let mut app = Scratch::new()?;
        let mut doc = app.active.doc();
        for key in ["case", "alternate", "redirect", "continue", "greeting"] {
            doc.variables.insert(key.into(), "private value".into());
        }
        let block = doc
            .blocks
            .iter_mut()
            .find(|b| matches!(b.kind, Kind::Instruction { .. }))
            .unwrap();
        block.enabled = false;
        block.options.variants.push(Variant {
            provider: "local".into(),
            model: "second".into(),
            text: "{{alternate}} {{bad choice}}".into(),
            local_only: false,
        });
        let history = doc
            .blocks
            .iter_mut()
            .find(|b| matches!(b.kind, Kind::History { .. }))
            .unwrap();
        history.kind = Kind::History {
            welcome: "{{greeting}}".into(),
        };
        history.options.continue_message = "{{continue}} {{time}}".into();
        history.options.steering_message = "{{redirect}}".into();
        let a = &mut app.active;
        a.draft = Draft::preset(doc);
        a.draft
            .set_text("{{case}} {{bad}} {{bad}} {{sq.name}} {{unfinished");
        let before = a.doc();
        app.handle(Input::Prompt(Control::CheckVariables))?;
        let out = &app.active.preview;
        assert_eq!(out.matches("{{bad}}").count(), 1);
        assert!(out.contains("(off)") && out.contains("second") && out.contains("{{bad choice}}"));
        assert!(out.contains("Welcome") && out.contains("literally"));
        assert!(out.contains("Unavailable") && out.contains("{{sq.name}}"));
        assert_eq!(out.matches("No prompt references").count(), 1);
        assert!(out.contains("“greeting”"));
        assert!(!out.contains("private value") && !out.contains("{{unfinished"));
        assert_eq!(app.active.doc(), before);
        Ok(())
    }
}
