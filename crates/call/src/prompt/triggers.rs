//! Evaluate a selected branch without mutable trigger state from another
//! call or retry. Depth counts visible nonempty lines, including replies.
//! Sticky time and cooldown advance once per user turn. Only the last
//! matching line for each rule is needed, even with unlimited scan depth.
use super::{Block, Condition, Kind, Part, Role};
use aho_corasick::AhoCorasick;
use std::collections::{BTreeMap, HashSet};

#[cfg(test)]
mod tests;

type Rule<'a> = (&'a Block, &'a Condition);

struct Keywords {
    words: Vec<String>,
    index: Option<AhoCorasick>,
    targets: Vec<Vec<usize>>,
    seen: Vec<bool>,
    found: Vec<usize>,
}

impl Keywords {
    fn new(rules: &[Rule<'_>]) -> Self {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, (_, c)) in rules.iter().enumerate() {
            for kw in c
                .keywords
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let group = groups.entry(kw.to_lowercase()).or_default();
                if group.last() != Some(&i) {
                    group.push(i);
                }
            }
        }
        let (words, targets): (Vec<_>, Vec<_>) = groups.into_iter().unzip();
        // Bound the additional memory used while compiling the matcher.
        // Literal matching has the same semantics for very large keywords.
        let index =
            if words.len() >= 8 && words.iter().map(String::len).sum::<usize>() <= 256 * 1024 {
                AhoCorasick::new(&words).ok()
            } else {
                None
            };
        Self {
            seen: vec![false; words.len()],
            found: Vec::new(),
            words,
            index,
            targets,
        }
    }
    fn matches(&mut self, s: &str) -> impl Iterator<Item = usize> + '_ {
        let text = s.to_lowercase();
        self.found.clear();
        if let Some(index) = &self.index {
            for hit in index.find_overlapping_iter(text.as_bytes()) {
                let key = hit.pattern().as_usize();
                if !self.seen[key] {
                    self.seen[key] = true;
                    self.found.push(key);
                    if self.found.len() == self.words.len() {
                        break;
                    }
                }
            }
            for &i in &self.found {
                self.seen[i] = false;
            }
        } else {
            for (i, kw) in self.words.iter().enumerate() {
                if text.contains(kw) {
                    self.found.push(i);
                }
            }
        }
        self.found
            .iter()
            .flat_map(|&i| self.targets[i].iter().copied())
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    latest: Option<usize>,
    sticky: usize,
    cooldown: usize,
    active: bool,
}
impl State {
    fn activate(&mut self, c: &Condition, turn: usize) {
        self.sticky = turn.saturating_add(c.sticky);
        self.cooldown = turn.saturating_add(c.cooldown).saturating_add(1);
        self.active = true;
    }
}

pub(super) fn triggers(blocks: &[&Block], history: &[Part]) -> HashSet<u32> {
    let rules: Vec<_> = blocks
        .iter()
        .filter_map(|b| b.condition.as_ref().map(|c| (*b, c)))
        .collect();
    if rules.is_empty() {
        return HashSet::new();
    }
    let Some(idx) = history.iter().rposition(|m| m.role == Role::User) else {
        return HashSet::new();
    };
    let independent = rules.iter().all(|(_, c)| c.sticky <= 1 && c.cooldown == 0);
    let depth = rules.iter().map(|(_, c)| c.depth).max().unwrap_or_default();
    let visible = |m: &Part| m.role != Role::System && !m.text.trim().is_empty();
    let start = if independent {
        // Nothing prior to this window can affect a rule.
        if depth == 0 {
            return HashSet::new();
        }
        history[..=idx]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, m)| visible(m))
            .nth(depth - 1)
            .map_or(0, |(i, _)| i)
    } else {
        0
    };
    let mut keys = Keywords::new(&rules);
    let mut states = vec![State::default(); rules.len()];
    let mut active = Vec::with_capacity(rules.len());
    // Static recursion edges depend on the resolved variant text alone.
    // Keep a bounded sparse cache, even for a fully connected cycle.
    let mut links: Vec<Option<Vec<usize>>> = vec![None; rules.len()];
    let mut budget = 65536;
    let (mut line, mut turn) = (0usize, 0usize);
    for (i, m) in history[start..=idx].iter().enumerate() {
        if visible(m) {
            line += 1;
            for k in keys.matches(&m.text) {
                states[k].latest = Some(line);
            }
        }
        if m.role != Role::User || (independent && start + i < idx) {
            continue;
        }
        active.clear();
        for (k, (_, c)) in rules.iter().enumerate() {
            let state = &mut states[k];
            state.active = state.sticky > turn;
            if state.cooldown <= turn && state.latest.is_some_and(|n| line - n < c.depth) {
                state.activate(c, turn);
            }
            if state.active {
                active.push(k);
            }
        }
        let max = active
            .iter()
            .filter_map(|&i| rules[i].1.recursion_depth)
            .min()
            .unwrap_or(2);
        let mut begin = 0;
        for _ in 0..if max == 0 {
            rules.len()
        } else {
            max.min(rules.len())
        } {
            let end = active.len();
            if begin == end || end == rules.len() {
                break;
            }
            for j in begin..end {
                let k = active[j];
                let (b, c) = rules[k];
                if c.prevent_recursion {
                    continue;
                }
                let Kind::Instruction { text, .. } = &b.kind else {
                    continue;
                };
                let temp;
                let targets = if let Some(saved) = &links[k] {
                    saved
                } else {
                    let mut dests: Vec<_> = keys
                        .matches(text)
                        .filter(|&i| i != k && !rules[i].1.exclude_recursion)
                        .collect();
                    dests.sort_unstable();
                    dests.dedup();
                    if dests.len() <= budget {
                        budget -= dests.len();
                        links[k].insert(dests)
                    } else {
                        temp = dests;
                        &temp
                    }
                };
                for &dest in targets {
                    let state = &mut states[dest];
                    if !state.active && state.cooldown <= turn {
                        state.activate(rules[dest].1, turn);
                        active.push(dest);
                    }
                }
            }
            begin = end;
        }
        turn += 1;
    }
    active.iter().map(|&i| rules[i].0.id).collect()
}
