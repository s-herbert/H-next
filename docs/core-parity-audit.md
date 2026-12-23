# Phase 4A — H behavior for the Rust rewrite

**Planned. No formal findings yet.** Study the original app in `../H` to establish what the Rust app should preserve or improve. The retired H-next Electron prototype is outside the audit.

This document owns behavioral evidence. Use [product direction](product.md) to judge tradeoffs, [architecture](architecture.md) for native design and [roadmap](roadmap.md) for priorities.

## How to run the audit

1. Record H's revision and relevant working tree changes. Inventory the workflows people rely on, including recovery paths. Read H's implementation, comments and regression tests. Treat old design notes as leads.
2. Trace each workflow in H. Where observation is needed, use synthetic data, controlled time and [H's isolated harness](../../H/docs/phase0.md). Record the outgoing request, presentation, actual effects and state after restart where relevant. Distinguish simulated delivery from listening evidence.
3. Specify the expected Rust outcome and a reproducible acceptance check. Separate intended behavior from defects, implementation details and new requests. Document proposed changes, rationale, gains and losses. Keep unknowns explicit.
4. In 4B, run those checks against the native app as each workflow lands. Record the Rust revision, evidence, remaining differences and any checks still unavailable.

| Area                      | What to investigate in H                                                                                                                                                                                                            |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Conversations and storage | Send, retry, edit, swipe, hide, reopen, search and interchange. Check branch isolation and sidequest inheritance, return and checkpoints.                                                                                           |
| Prompts and identity      | Trace speaker, preset, variables, triggers, tool overrides and preview for the same branch. Check what happens after a shared preset is deleted.                                                                                    |
| Models and generation     | Switch A → B → A across a retry and restart. Inspect history, model attribution per swipe, tool results, partial streams and provider-specific state.                                                                               |
| Tools and interruptions   | Compare completion, truncation, cancellation, delayed results and failure halfway through a batch. Check which actions actually ran and when their results became durable.                                                          |
| Speech and captions       | Trace how H's audio worklet and consumed samples drive captions. Check alignment data separately from playback position. Test system speech separately where sample counts are unavailable.                                         |
| Playback, media and WebGL | Follow a guided session through queued speech, Binaurals, a user interruption, video pause or seek and resumed playback. Check live text, transitions, caption highlighting and player controls. Count forced manual interventions. |
| Setup and recovery        | Check prompt editing, user overrides, keyboard navigation, model configuration, dictation, attachment lifetime, permissions, saved player state and restart.                                                                        |
| Plugin boundaries         | Identify what users rely on in H. For each planned extraction, specify what must still work with the plugin absent, disabled or reloaded.                                                                                           |

## Candidate scenarios

These are questions to investigate in H and turn into native checks. Some cases may expose behavior that H does not support. Record that distinction.

- Retry, edit an earlier turn or hide a message. Inspect history, variables and triggers for text from the wrong branch.
- Remove a shared preset used by another conversation. Reopen that conversation and inspect the next speaker and instructions.
- Supply a valid tool call in a response that hits the output limit. Compare streaming and complete responses across adapters. Check partial text and whether an action fires.
- Send “Okay” while the first sentence is playing and “I will add the tones” is queued. Have the next turn request tones without speech. Record the actual order of speech, captions and tone onset.
- Use a fixed speech recording and word timings. Measure caption offset at the beginning, middle and end, including after stalls. Keep the fixture for [native timing checks](architecture.md#from-a-word-to-a-displayed-frame).

## Audit record and exit

Use a stable ID for each behavior.

| Field           | Record                                                                                                                |
| --------------- | --------------------------------------------------------------------------------------------------------------------- |
| H evidence      | Workflow, revision, source and test locations, inputs, reproduction steps, observations and unknowns                  |
| Assessment      | Preserve, improve, move to a named plugin or flag for a decision. Identify defects separately.                        |
| Rust target     | Priority, expected behavior, rationale, gains and losses, fallback with plugins off and a repeatable acceptance check |
| Native evidence | Pending until 4B. Record actual results, deviations, remaining checks and disposition as the implementation lands.    |

Keep new proposals separate. H already records a model label per reply. Preserving that behavior belongs in the audit. Inspecting historical preset revisions is a new core feature.

Phase 4A produces a prioritized set of behavioral requirements and acceptance checks. Phase 4B applies them in Rust. Use the [roadmap](roadmap.md#execution-order) for exit criteria.
