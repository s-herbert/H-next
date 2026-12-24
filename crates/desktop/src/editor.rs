use h_call::prompt::{Block, Kind, Preset, complete, variable_names};
use iced_wgpu::Renderer;
use iced_widget::text_editor::{
    Action, Binding, Content, Cursor, Edit, KeyPress, Position, Status,
};
use std::time::{Duration, Instant};

/// Focus is checked here because Iced asks *all* editors for a binding.
pub fn key<M>(press: KeyPress, undo: M, redo: M) -> Option<Binding<M>> {
    if matches!(press.status, Status::Focused { .. })
        && press.modifiers.command()
        && !press.modifiers.alt()
    {
        match press.key.to_latin(press.physical_key) {
            Some('z') if !press.modifiers.shift() => return Some(Binding::Custom(undo)),
            Some('y' | 'z') => return Some(Binding::Custom(redo)),
            _ => {}
        }
    }
    Binding::from_key_press(press)
}

#[derive(PartialEq, Eq)]
enum Run {
    Setting(String),
    Type,
    Backspace,
    Delete,
}

fn position(text: &str, end: usize) -> Position {
    let prefix = &text[..end];
    Position {
        line: prefix.bytes().filter(|&b| b == b'\n').count(),
        column: prefix.rsplit('\n').next().unwrap_or("").len(),
    }
}
fn absolute(text: &str, p: Position) -> usize {
    text.split_inclusive('\n')
        .take(p.line)
        .map(str::len)
        .sum::<usize>()
        + p.column
}

use std::sync::Arc;
use std::{
    cell::OnceCell,
    collections::{HashSet, VecDeque},
};

/// Ordinary text edits share the unchanged stack. A reorder, variant change
/// or restored revision is also one undoable operation.
#[derive(Clone, Default)]
struct Stack {
    base: Arc<Preset>,
    retained: usize,
    selected: u32,
    variant: Option<usize>,
}
impl Stack {
    fn read(&self) -> &str {
        let Some(block) = self.base.blocks.iter().find(|b| b.id == self.selected) else {
            return "";
        };
        if let Some(i) = self.variant
            && let Some(v) = block.options.variants.get(i)
        {
            return &v.text;
        }
        match &block.kind {
            Kind::Instruction { text, .. } => text,
            Kind::History { welcome } => welcome,
            _ => "",
        }
    }
}
// Count the text and containers retained by immutable stacks in undo.
// This is a payload bound, not an estimate of the allocator's page count.
fn retained(doc: &Preset) -> usize {
    let mut bytes = std::mem::size_of_val(doc.blocks.as_slice());
    for b in &doc.blocks {
        let o = &b.options;
        bytes += b.name.capacity()
            + match &b.kind {
                Kind::History { welcome } => welcome.capacity(),
                Kind::Instruction { text, .. } => text.capacity(),
                _ => 0,
            };
        bytes += b
            .require
            .iter()
            .chain(&b.exclude)
            .map(|s| s.capacity() + size_of::<String>())
            .sum::<usize>();
        bytes += b.condition.as_ref().map_or(0, |c| c.keywords.capacity());
        bytes += o.xml.capacity()
            + o.continue_message.capacity()
            + o.steering_message.capacity()
            + o.hidden_ranges.capacity();
        bytes += std::mem::size_of_val(o.variants.as_slice());
        for v in &o.variants {
            bytes += v.provider.capacity() + v.model.capacity() + v.text.capacity();
        }
    }
    for (name, setting) in &doc.tools {
        bytes += name.capacity() + setting.description.capacity();
        for (k, v) in &setting.fields {
            bytes += k.capacity() + v.capacity() + 2 * size_of::<String>();
        }
    }
    for (name, v) in &doc.variables {
        bytes += name.capacity()
            + std::mem::size_of_val(v.values())
            + v.values().iter().map(String::capacity).sum::<usize>();
    }
    bytes
}
struct Snapshot {
    text: String,
    cursor: Cursor,
    stack: Stack,
}
pub struct Draft {
    pub content: Content<Renderer>,
    stack: Stack,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    run: Option<(Run, Instant)>,
    names: OnceCell<Vec<String>>,
    prefix: OnceCell<Option<String>>,
}
impl Draft {
    pub fn new(text: &str) -> Self {
        Self {
            content: Content::with_text(text),
            stack: Default::default(),
            undo: VecDeque::new(),
            redo: vec![],
            run: None,
            names: OnceCell::new(),
            prefix: OnceCell::new(),
        }
    }
    pub fn at_end(text: &str) -> Self {
        let mut doc = Self::new(text);
        doc.content.move_to(Cursor {
            position: position(text, text.len()),
            selection: None,
        });
        doc
    }
    pub fn text(&self) -> String {
        self.content.text()
    }
    pub fn set_text(&mut self, text: &str) {
        self.remember();
        self.invalidate();
        self.content = Self::at_end(text).content;
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.content.text(),
            cursor: self.content.cursor(),
            stack: self.stack.clone(),
        }
    }
    fn invalidate(&mut self) {
        self.prefix.take();
        self.names.take();
    }
    fn restore(&mut self, s: Snapshot) {
        self.run = None;
        self.invalidate();
        self.content = Content::with_text(&s.text);
        self.content.move_to(s.cursor);
        self.stack = s.stack;
    }
    fn remember(&mut self) {
        self.run = None;
        self.push(self.snapshot())
    }
    fn push(&mut self, snap: Snapshot) {
        self.redo.clear();
        self.undo.push_back(snap);
        self.trim();
    }
    fn trim(&mut self) {
        // A sequence of edits to one text shares one Arc. Only charge a
        // stack when dropping it would actually free the retained payload.
        let mut last = &self.stack.base;
        let mut keep = 0;
        let mut bytes = 0;
        for s in self.undo.iter().rev().take(64) {
            bytes += s.text.capacity();
            if !Arc::ptr_eq(last, &s.stack.base) {
                bytes += s.stack.retained;
                last = &s.stack.base;
            }
            if keep > 0 && bytes > 4 * 1024 * 1024 {
                break;
            }
            keep += 1;
        }
        self.undo.drain(..self.undo.len() - keep);
    }
    /// Group typing in one field. After the first edit the active stack is
    /// unique and changes in place. An invalid field must fail before writing.
    pub(crate) fn setting<E>(
        &mut self,
        key: String,
        apply: impl FnOnce(&mut Preset) -> Result<(), E>,
    ) -> Result<(), E> {
        let current = Run::Setting(key);
        let now = Instant::now();
        let same = self.run.as_ref().is_some_and(|(kind, at)| {
            *kind == current && now.duration_since(*at) < Duration::from_millis(650)
        });
        let before = (!same).then(|| self.snapshot());
        apply(Arc::make_mut(&mut self.stack.base))?;
        self.stack.retained = retained(&self.stack.base);
        if let Some(snap) = before {
            self.push(snap);
        }
        self.run = Some((current, now));
        Ok(())
    }
    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop_back() {
            self.redo.push(self.snapshot());
            self.restore(s)
        }
    }
    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push_back(self.snapshot());
            self.restore(s)
        }
    }
    pub fn edit(&mut self, action: Action) {
        let run = match action {
            Action::Edit(Edit::Insert(ch)) if !ch.is_whitespace() => Some(Run::Type),
            Action::Edit(Edit::Backspace) => Some(Run::Backspace),
            Action::Edit(Edit::Delete) => Some(Run::Delete),
            _ => None,
        };
        let now = Instant::now();
        if action.is_edit()
            && !self.run.as_ref().is_some_and(|(kind, last)| {
                Some(kind) == run.as_ref() && now.duration_since(*last) < Duration::from_millis(650)
            })
        {
            self.remember()
        }
        self.run = run.map(|kind| (kind, now));
        self.prefix.take();
        if action.is_edit() {
            self.names.take();
        }
        self.content.perform(action);
    }
    pub fn preset(doc: Preset) -> Self {
        let mut draft = Self::new("");
        draft.open(doc, None, None);
        draft.undo.clear();
        draft
    }
    pub fn has_work(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty() || self.content.selection().is_some()
    }
    pub fn selected(&self) -> u32 {
        self.stack.selected
    }
    pub fn variant(&self) -> Option<usize> {
        self.stack.variant
    }
    pub fn base(&self) -> &Preset {
        &self.stack.base
    }
    pub fn block(&self) -> Option<&Block> {
        self.base().blocks.iter().find(|b| b.id == self.selected())
    }
    pub fn document(&self) -> Preset {
        let mut doc = self.base().clone();
        if let Some(b) = doc.blocks.iter_mut().find(|b| b.id == self.selected()) {
            let current = self.content.text();
            if let Some(i) = self.variant()
                && let Some(v) = b.options.variants.get_mut(i)
            {
                v.text = current;
            } else {
                match &mut b.kind {
                    Kind::Instruction { text, .. } => *text = current,
                    Kind::History { welcome } => *welcome = current,
                    _ => {}
                }
            }
        }
        doc
    }
    pub fn open(&mut self, doc: Preset, selected: Option<u32>, variant: Option<usize>) {
        let target = selected
            .and_then(|id| doc.blocks.iter().find(|b| b.id == id))
            .or_else(|| {
                doc.blocks
                    .iter()
                    .find(|b| matches!(b.kind, Kind::Instruction { .. }))
            })
            .or_else(|| doc.blocks.first());
        let selected = target.map_or(0, |b| b.id);
        let variant = variant.filter(|&i| target.is_some_and(|b| i < b.options.variants.len()));
        self.remember();
        let changed = (self.stack.selected, self.stack.variant) != (selected, variant);
        if doc != *self.stack.base {
            self.stack.retained = retained(&doc);
            self.stack.base = Arc::new(doc);
            self.trim();
        }
        self.stack.selected = selected;
        self.stack.variant = variant;
        if changed || self.stack.read() != self.content.text() {
            self.invalidate();
            self.content = Content::with_text(self.stack.read());
        }
    }
    pub fn reorder(&mut self) {
        let mut doc = self.document();
        let (Some(a), Some(b)) = (
            doc.blocks.iter().position(|b| b.id == self.selected()),
            doc.blocks
                .iter()
                .position(|b| matches!(b.kind, Kind::History { .. })),
        ) else {
            return;
        };
        doc.blocks.swap(a, b);
        self.open(doc, Some(self.selected()), self.variant())
    }
    pub fn variables(&self) -> &[String] {
        self.names.get_or_init(|| {
            let mut names = Vec::new();
            let text = self.content.text();
            let mut seen = HashSet::new();
            for key in variable_names(&text) {
                if seen.insert(key) {
                    names.push(key.to_owned());
                }
            }
            names
        })
    }
    pub fn warning(&self, known: impl Fn(&str) -> bool) -> String {
        let missing = self
            .variables()
            .iter()
            .filter(|name| !known(name))
            .take(8)
            .map(|s| s.chars().take(124).collect::<String>())
            .collect::<Vec<_>>();
        if missing.is_empty() {
            String::new()
        } else {
            format!("Unresolved  {}", missing.join(", "))
        }
    }
    pub fn prefix(&self) -> Option<&str> {
        self.prefix
            .get_or_init(|| {
                let p = self.content.cursor().position;
                let line = self.content.line(p.line)?;
                let (_, q) = line.text.get(..p.column)?.rsplit_once("{{")?;
                q.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                    .then(|| q.into())
            })
            .as_deref()
    }
    pub fn complete(&mut self, key: &str) {
        if self.prefix().is_none() {
            self.edit(Action::Edit(Edit::Paste(Arc::new(format!(
                "{{{{{key}}}}}"
            )))));
            return;
        }
        let mut snap = self.snapshot();
        let offset = absolute(&snap.text, snap.cursor.position);
        if let Some((text, next)) = complete(&snap.text, offset, key) {
            self.remember();
            snap.cursor = Cursor {
                position: position(&text, next),
                selection: None,
            };
            snap.text = text;
            self.restore(snap);
        }
    }
    /// Match the literal text, wrapping exactly once. Positions in the
    /// renderer are UTF-8 byte offsets in a line, never scalar counts.
    pub fn find(&mut self, needle: &str, back: bool) -> bool {
        if needle.is_empty() {
            return false;
        }
        let text = self.text();
        let cursor = self.content.cursor();
        let end = absolute(&text, cursor.position);
        let start = cursor.selection.map_or(end, |p| absolute(&text, p));
        let index = if back {
            text.get(..start.min(end))
                .and_then(|s| s.rfind(needle))
                .or_else(|| text.rfind(needle))
        } else {
            let cut = end.max(start);
            text.get(cut..)
                .and_then(|s| s.find(needle))
                .map(|i| i + cut)
                .or_else(|| text.find(needle))
        };
        let Some(i) = index else { return false };
        self.run = None;
        self.prefix.take();
        self.content.move_to(Cursor {
            position: position(&text, i + needle.len()),
            selection: Some(position(&text, i)),
        });
        true
    }
    pub fn replace(&mut self, needle: &str, with: &str, all: bool) -> usize {
        if needle.is_empty() {
            return 0;
        }
        if all {
            let source = self.text();
            let count = source.matches(needle).count();
            if count > 0 {
                self.set_text(&source.replace(needle, with))
            }
            count
        } else {
            if self.content.selection().as_deref() != Some(needle) && !self.find(needle, false) {
                return 0;
            }
            self.edit(Action::Edit(Edit::Paste(Arc::new(with.to_owned()))));
            self.find(needle, false);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directions_unicode_completion_and_bounded_history() {
        let mut doc = Draft::at_end("أهلا\n👋 {{us");
        assert_eq!(doc.prefix(), Some("us"));
        doc.complete("user");
        assert_eq!(doc.text(), "أهلا\n👋 {{user}}");
        assert!(doc.find("أهلا", false));
        assert_eq!(doc.content.selection().as_deref(), Some("أهلا"));
        assert_eq!(doc.replace("أهلا", "Hi", false), 1);
        assert!(doc.find("user", true));
        assert_eq!(doc.replace("user", "name", true), 1);
        assert_eq!(doc.text(), "Hi\n👋 {{name}}");
        doc.undo();
        doc.undo();
        assert_eq!(doc.text(), "أهلا\n👋 {{user}}");
        doc.undo();
        assert_eq!(doc.text(), "أهلا\n👋 {{us");
        doc.redo();
        assert_eq!(doc.content.selection().as_deref(), Some("أهلا"));
        doc.edit(Action::Move(iced_widget::text_editor::Motion::DocumentEnd));
        for c in "abc".chars() {
            doc.edit(Action::Edit(Edit::Insert(c)))
        }
        assert!(doc.text().ends_with("abc"));
        doc.undo();
        assert!(doc.text().ends_with("{{user}}"));
        assert!(doc.undo.len() <= 2);
    }

    #[test]
    fn setting_runs_share_large_stacks_and_undo_counts_hidden_payloads() {
        let mut preset = Preset::default();
        preset
            .variables
            .insert("large".into(), "x".repeat(1024 * 1024).as_str().into());
        let mut draft = Draft::preset(preset);
        for i in 0..22 {
            draft
                .setting("name".into(), |p| {
                    p.variables
                        .insert("tiny".into(), i.to_string().as_str().into());
                    Ok::<(), ()>(())
                })
                .unwrap();
        }
        assert_eq!(draft.undo.len(), 1);
        draft.undo();
        assert!(!draft.base().variables.contains_key("tiny"));
        draft.redo();
        assert_eq!(draft.base().variables["tiny"].values(), ["21"]);
        for i in 0..20 {
            draft
                .setting(i.to_string(), |p| {
                    p.local_only = i % 2 == 1;
                    Ok::<(), ()>(())
                })
                .unwrap();
        }
        assert_eq!(draft.undo.len(), 3);
        for i in 0..20 {
            draft.set_text(&format!("edit {i}"));
        }
        assert_eq!(draft.undo.len(), 23);
        draft.undo();
        assert_eq!(draft.text(), "edit 18");
        draft.redo();
        assert_eq!(draft.text(), "edit 19");
    }

    #[test]
    fn variable_hints_follow_edits_and_undo_without_expanding_values() {
        let mut d = Draft::at_end("{{x}} {{x}} {{missing}} {{us");
        assert_eq!(d.prefix(), Some("us"));
        assert_eq!(d.warning(|k| k == "x"), "Unresolved  missing");
        d.complete("user");
        assert_eq!(d.prefix(), None);
        assert_eq!(d.variables(), ["x", "missing", "user"]);
        d.undo();
        assert_eq!(d.variables(), ["x", "missing"]);
        assert_eq!(d.prefix(), Some("us"));
        d.set_text("{{a\nb}} {{x}}");
        assert_eq!(d.variables(), ["x"]);
    }
}
