# Phase 4A — Core parity audit

**Planned. No formal findings yet.** H is the mature reference. The Electron prototype in H-next is a comparison point. Rust is the replacement target. The [first Phase 4 build](handoff.md) matched H in 11 shared scenarios. That establishes parity for those scenarios alone.

The goal is to preserve or improve the experience of a [live call](product.md). This document owns behavioral evidence. Record decisions about the native design in [architecture](architecture.md) and priorities in [roadmap](roadmap.md). Compare outcomes across technology changes, including a core feature that requires an installed plugin to reproduce the full H workflow.

## How to run the audit

1. Record H and prototype revisions and relevant working tree changes. Inventory H's user workflows, implementation, regression tests and comments first. Include behavior with no equivalent in the prototype. Treat old design notes as leads. The table below is a starting point.
2. Trace the same action through H and the prototype where possible. Use synthetic data, controlled time, [H verification](../../H/docs/phase0.md) and [hidden prototype checks](verification.md). Compare the outgoing request, presentation, actual effects and state after restart. Distinguish simulated delivery from listening evidence.
3. Record each meaningful difference and any shared defect. Preserve unknowns and tradeoffs. Specify the expected native outcome and a reproducible check. Complete 4A before changing application code.
4. In 4B, add native evidence to the same records as each flow lands. Keep the original comparisons intact. Track unavailable checks explicitly.

| Area                      | What to compare                                                                                                                                                                                                                     |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Conversations and storage | Send, retry, edit, swipe, hide, reopen, search and interchange. Check branch isolation and sidequest inheritance, return and checkpoints.                                                                                           |
| Prompts and identity      | Trace speaker, preset, variables, triggers, tool overrides and preview for the same branch. Check what happens after a shared preset is deleted.                                                                                    |
| Models and generation     | Switch A → B → A across a retry and restart. Inspect history, model attribution per swipe, tool results, partial streams and provider-specific state.                                                                               |
| Tools and interruptions   | Compare completion, truncation, cancellation, delayed results and failure halfway through a batch. Check which actions actually ran and when their results became durable.                                                          |
| Speech and captions       | Compare H’s audio worklet and sample counter with H-next’s narrator. Check alignment data separately from playback position. Test system speech separately where sample counts are unavailable.                                     |
| Playback, media and WebGL | Follow a guided session through queued speech, Binaurals, a user interruption, video pause or seek and resumed playback. Check live text, transitions, caption highlighting and player controls. Count forced manual interventions. |
| Setup and recovery        | Check prompt editing, user overrides, keyboard navigation, model configuration, dictation, attachment lifetime, permissions, saved player state and restart.                                                                        |
| Plugin boundaries         | Identify H behavior to preserve with a package installed, then verify what remains usable when it is absent, disabled or reloaded.                                                                                                  |

## Starting points to reproduce

These earlier observations and [limited design probes](architecture.md#evidence-appendix) guide the audit. Verify each against H and the Electron prototype before classifying it. Look for equivalent behavior even when names or available controls differ.

- Retry with `{{lastMessage}}` enabled. Check whether the discarded reply or a hidden message reaches the next prompt.
- Delete a shared preset used by another conversation. Reopen that conversation and inspect the next speaker and instructions.
- Supply a valid tool call in a response that hits the output limit. Compare streaming and complete responses across adapters. Check partial text and whether an action fires.
- Send “Okay” while the first sentence is playing and “I will add the tones” is queued. Have the next turn request tones. Record the actual order of speech, captions and tone onset.
- Use the same speech recording and word timings in both apps. Measure caption offset at the beginning, middle and end, including after stalls. Report timing errors and perceptible drift separately. The prototype polls audio playback position. The [native target](architecture.md#from-a-word-to-a-displayed-frame) uses consumed samples.

## Audit record and exit

For each behavior, use a stable ID and record the following.

| Field           | Record                                                                                                                                                                      |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Reference       | Workflow, versions, source and test locations, inputs, steps and observed H behavior                                                                                        |
| Prototype       | Evidence, comparison, rationale where known, gains and losses. Mark absent or unverified behavior explicitly.                                                               |
| Assessment      | Classify parity as preserved, improved, deferred to a named plugin, regressed or omitted, or needs a decision. Assess correctness independently. Both apps can share a bug. |
| Target          | Priority, impact, intended native outcome, core fallback for plugin work, unresolved questions and repeatable acceptance check                                              |
| Native evidence | Initially pending. Later include revision, test or trace, actual result, remaining manual checks and disposition.                                                           |

Keep new proposals separate. H already records a model label per reply. Recovering that behavior belongs in the audit. Inspecting historical preset revisions is a new core feature.

Phase 4A produces a prioritized gap list and explicit acceptance checks. Phase 4B applies them in Rust. Use the [roadmap](roadmap.md#execution-order) for exit criteria.
