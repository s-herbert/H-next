//! Per-conversation multiline editor. Typing never sends model requests,
//! including during IME composition. A ticket, not a key timer, decides Steer.
use super::*;
use iced_wgpu::core::keyboard::{Key, key::Named};
use iced_widget::text_editor::{Binding, Status};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum Change {
    Type(text_editor::Action),
    Undo,
    Redo,
    Insert(String),
}

#[derive(Default)]
pub(super) struct Hints {
    items: Vec<String>,
    warning: String,
    save: Option<Instant>,
    names: Option<std::collections::BTreeSet<String>>,
}

impl Scratch {
    pub(crate) fn paste(&mut self, plain: Option<String>) {
        if let Some(text) = plain.filter(|s| !s.is_empty()) {
            self.update(Input::Write(Change::Type(text_editor::Action::Edit(
                text_editor::Edit::Paste(text.into()),
            ))));
        } else if let Some(seq) = crate::picture::sequence() {
            self.update(Input::Files(files::Action::Clipboard(seq)))
        }
    }
    pub(super) fn change(&mut self, action: Change) -> Result<()> {
        let d = &mut self.active.composer;
        let dirty = match action {
            Change::Type(a) => {
                let dirty = a.is_edit();
                d.edit(a);
                dirty
            }
            Change::Undo => {
                d.undo();
                true
            }
            Change::Redo => {
                d.redo();
                true
            }
            Change::Insert(key) => {
                d.complete(&key);
                true
            }
        };
        if dirty {
            self.composer_dirty();
        }
        self.composer_hints()
    }
    pub(super) fn composer_dirty(&mut self) {
        self.active.preview = Default::default();
        self.active.hints.save = Some(Instant::now() + Duration::from_millis(450));
    }
    pub(super) fn needs_save(&self) -> bool {
        self.active.hints.save.is_some()
    }
    pub(super) fn flush_composer(&mut self) -> Result<()> {
        if self.active.hints.save.is_some_and(|t| t <= Instant::now()) {
            if let Err(error) = self.persist_composer() {
                self.active.hints.save = Some(Instant::now() + Duration::from_secs(1));
                return Err(error);
            }
            self.active.hints.save = None;
        }
        Ok(())
    }
    pub(super) fn refresh_hints(&mut self) -> Result<()> {
        self.active.hints.names = None;
        self.composer_hints()
    }
    pub(super) fn composer_hints(&mut self) -> Result<()> {
        let call = self.active.call;
        let draft = &self.active.composer;
        let hints = &mut self.active.hints;
        hints.items.clear();
        hints.warning.clear();
        if draft.prefix().is_none() && draft.variables().is_empty() {
            return Ok(());
        }
        let prefix = draft.prefix();
        // Use the applied revision and current call. An unsaved prompt
        // preview may expose different variables from the next actual send.
        if hints.names.is_none() {
            hints.names = Some(self.db.run(move |h| {
                let Some(setup) = h.db.setup(call)? else {
                    return Ok(Default::default());
                };
                let doc = h.db.inspect(setup.plan.revision)?;
                // Completion only needs names. The exact duration is
                // evaluated at admission, after adding this user turn.
                Ok(h.db
                    .call_values(call, &h.observations())?
                    .values
                    .into_keys()
                    .chain(doc.variables.into_keys())
                    .chain(["idle".to_owned(), "idle_sq".to_owned()])
                    .collect())
            })?)
        }
        let vars = hints.names.as_ref().unwrap();
        if let Some(part) = prefix {
            hints.items = vars
                .iter()
                .filter(|k| k.starts_with(part))
                .take(4)
                .cloned()
                .collect()
        }
        hints.warning = draft
            .warning(|s| vars.contains(s))
            .chars()
            .take(92)
            .collect();
        Ok(())
    }
    pub(super) fn completions(&self) -> Option<Element<'_, Input, Theme, Renderer>> {
        let hints = &self.active.hints;
        if hints.items.is_empty() && hints.warning.is_empty() {
            return None;
        }
        let mut choices = row![].spacing(6);
        for item in &hints.items {
            choices = choices.push(
                look::button(text(format!("{{{{{item}}}}}")).size(13))
                    .on_press(Input::Write(Change::Insert(item.clone()))),
            );
        }
        if !hints.warning.is_empty() {
            choices = choices.push(text(&hints.warning).size(13))
        }
        Some(choices.wrap().into())
    }
    pub(super) fn message_editor(&self) -> Element<'_, Input, Theme, Renderer> {
        let queued = self.queued();
        let recall = queued || self.state.series.is_some();
        let first = self.active.hints.items.first();
        let navigate = self.active.composer.content.is_empty() && !self.chrome.composing;
        text_editor(&self.active.composer.content)
            .id("composer")
            .placeholder(if queued {
                "Enter to steer  ·  Up to edit"
            } else {
                "Say something…"
            })
            .padding([9, 4])
            .size(17)
            .min_height(20.)
            .max_height(88.)
            .height(iced_wgpu::core::Length::Shrink)
            .on_action(|a| Input::Write(Change::Type(a)))
            .style(look::writing)
            .key_binding(move |key| {
                if matches!(key.status, Status::Focused { .. })
                    && key.modifiers.command()
                    && !key.modifiers.alt()
                    && key.key.to_latin(key.physical_key) == Some('v')
                {
                    return Some(Binding::Custom(Input::Paste(key.modifiers.shift())));
                }
                if matches!(key.status, Status::Focused { .. })
                    && !key.modifiers.shift()
                    && !key.modifiers.alt()
                {
                    match key.key {
                        Key::Named(Named::Tab | Named::Enter)
                            if first.is_some() && !key.modifiers.command() =>
                        {
                            return first
                                .cloned()
                                .map(|k| Binding::Custom(Input::Write(Change::Insert(k))));
                        }
                        Key::Named(Named::Enter) => return Some(Binding::Custom(Input::Send)),
                        Key::Named(Named::ArrowUp) if recall && !key.modifiers.command() => {
                            return Some(Binding::Custom(Input::Recall));
                        }
                        // A completed send leaves the caret here, even
                        // after the composer has receded.
                        Key::Named(
                            Named::ArrowUp
                            | Named::ArrowDown
                            | Named::ArrowLeft
                            | Named::ArrowRight
                            | Named::PageUp
                            | Named::PageDown,
                        ) if navigate && key.modifiers.is_empty() => return None,
                        _ => {}
                    }
                }
                crate::editor::key(key, Input::Write(Change::Undo), Input::Write(Change::Redo))
            })
            .into()
    }
    #[cfg(test)]
    pub(super) fn set_composer(&mut self, text: &str) -> Result<()> {
        self.active.composer = Draft::at_end(text);
        self.composer_dirty();
        self.composer_hints()
    }
    #[cfg(test)]
    pub(crate) fn composed(&self) -> String {
        self.active.composer.text()
    }
}
