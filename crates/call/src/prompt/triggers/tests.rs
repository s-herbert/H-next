//! Compare with the literal backward scan on short branches, independently
//! of the optimized index and the order in which it reports matches.
use super::*;

impl Condition {
    fn matches(&self, s: &str) -> bool {
        let lower = s.to_lowercase();
        self.keywords
            .split(',')
            .map(str::trim)
            .any(|kw| !kw.is_empty() && lower.contains(&kw.to_lowercase()))
    }
}
// Recompute from this branch so a preview or a discarded sibling cannot
// consume a cooldown. H's scan counts nonempty lines, including replies.
fn reference(blocks: &[&Block], history: &[Part]) -> HashSet<u32> {
    let rules: Vec<_> = blocks
        .iter()
        .filter_map(|b| b.condition.as_ref().map(|c| (*b, c)))
        .collect();
    let mut active = HashSet::new();
    if rules.is_empty() {
        return active;
    }
    let mut until = BTreeMap::new();
    for (turn, (idx, _)) in history
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == Role::User)
        .enumerate()
    {
        active.clear();
        for (b, c) in &rules {
            let (sticky, cooldown) = until.get(&b.id).copied().unwrap_or_default();
            if sticky > turn {
                active.insert(b.id);
            }
            if cooldown <= turn
                && history[..=idx]
                    .iter()
                    .rev()
                    .filter(|m| m.role != Role::System && !m.text.trim().is_empty())
                    .take(c.depth)
                    .any(|m| c.matches(&m.text))
            {
                active.insert(b.id);
                until.insert(
                    b.id,
                    (
                        turn.saturating_add(c.sticky),
                        turn.saturating_add(c.cooldown).saturating_add(1),
                    ),
                );
            }
        }
        let max = rules
            .iter()
            .filter(|(b, _)| active.contains(&b.id))
            .filter_map(|(_, c)| c.recursion_depth)
            .min()
            .unwrap_or(2);
        for _ in 0..if max == 0 {
            rules.len()
        } else {
            max.min(rules.len())
        } {
            let before = active.clone();
            for (b, c) in &rules {
                if active.contains(&b.id)
                    || c.exclude_recursion
                    || until.get(&b.id).is_some_and(|v| v.1 > turn)
                {
                    continue;
                }
                if rules.iter().any(|(other, rule)| {
                    before.contains(&other.id)
                        && !rule.prevent_recursion
                        && matches!(&other.kind,Kind::Instruction{text,..} if c.matches(text))
                }) {
                    active.insert(b.id);
                    until.insert(
                        b.id,
                        (
                            turn.saturating_add(c.sticky),
                            turn.saturating_add(c.cooldown).saturating_add(1),
                        ),
                    );
                }
            }
            if before == active {
                break;
            }
        }
    }
    active
}

fn rule(i: usize, seed: usize, stateless: bool) -> Block {
    let n = seed + i;
    let mut b = Block::new(
        i as u32 + 20,
        "rule",
        Kind::Instruction {
            role: Role::System,
            text: format!("next{} {}", (i + 1) % 13, ["lake", "blue", "other"][i % 3]),
        },
    );
    b.condition = Some(Condition {
        keywords: format!(
            " {} , NEXT{i},,\t{}",
            [
                "a", "AKE", "lake", "Blu", "Water", "À", "Ρ", "blue", "next", "水", "ß", "lake",
                "Lake"
            ][i % 13],
            if i == 0 { "AKE" } else { "" }
        ),
        depth: [0, 1, 2, 4, 7, usize::MAX][n % 6],
        sticky: if stateless { n % 2 } else { n % 4 },
        cooldown: if stateless { 0 } else { n % 3 },
        prevent_recursion: n.is_multiple_of(5),
        exclude_recursion: n.is_multiple_of(7),
        recursion_depth: [None, Some(1), Some(0), Some(3)][seed % 4],
    });
    b
}

#[test]
fn nested_overlapping_keywords_preserve_branch_results_at_every_turn() {
    let history: Vec<_> = (0..24)
        .map(|i| {
            Part::plain(
                [
                    Role::User,
                    Role::Assistant,
                    Role::User,
                    Role::System,
                    Role::Assistant,
                ][i % 5],
                [
                    "",
                    "lake",
                    "wATer",
                    "  ",
                    "À",
                    "blue lake",
                    "界水",
                    "ordinary",
                    "Straße",
                    "Ρ",
                    "next12",
                ][i % 11]
                    .into(),
            )
        })
        .collect();
    for n in [1, 2, 13] {
        for seed in 0..8 {
            for stateless in [true, false] {
                let blocks: Vec<_> = (0..n).map(|i| rule(i, seed, stateless)).collect();
                let rules: Vec<_> = blocks.iter().collect();
                for i in 0..=history.len() {
                    assert_eq!(
                        triggers(&rules, &history[..i]),
                        reference(&rules, &history[..i]),
                        "rules {n}, seed {seed}, through {i}, stateless {stateless}"
                    );
                }
            }
        }
    }
}

#[test]
fn deep_scan_does_not_revisit_all_prior_lines_on_each_miss() {
    let mut blocks: Vec<_> = (0..64).map(|i| rule(i, 5, false)).collect();
    for b in &mut blocks {
        let c = b.condition.as_mut().unwrap();
        c.depth = usize::MAX;
        c.cooldown = 0;
        c.prevent_recursion = true;
    }
    let rules: Vec<_> = blocks.iter().collect();
    let mut history: Vec<_> = (0..12000)
        .map(|_| Part::plain(Role::User, "nothing to see here".into()))
        .collect();
    history[0].text = "水".into();
    let active = triggers(&rules, &history);
    assert_eq!(
        active,
        (0..64).filter(|i| i % 13 == 9).map(|i| 20 + i).collect()
    );
}
